{
  config,
  lib,
  pkgs,
  ...
}:
let
  cfg = config.services.piqueld;
  withoutNulls = lib.filterAttrsRecursive (_: value: value != null);
  absolutePath = lib.types.strMatching "/.+";
  nodeName = lib.types.strMatching "[A-Za-z0-9]([A-Za-z0-9-]{0,61}[A-Za-z0-9])?";
  # A `_file` setting, which piqueld gets as a systemd credential: a string,
  # not a path, so the secret is never copied into the Nix store. Its
  # description says what the file holds, then `more`, which may be empty.
  credentialFile =
    what: more:
    lib.mkOption {
      type = lib.types.nullOr absolutePath;
      default = null;
      description = "${what}, such as an agenix secret, passed to piqueld as a systemd credential.${more}";
    };
  # Whether `dir` is a dedicated directory below `parent`, such as /var/lib/.
  dedicatedBelow =
    parent: dir:
    lib.hasPrefix parent dir
    && lib.all (part: part != "" && part != "." && part != "..") (
      lib.splitString "/" (lib.removePrefix parent dir)
    );
  tunnel = cfg.settings.ingress.tunnel;
  # `_file` settings name host files. systemd copies each into the unit's
  # private $CREDENTIALS_DIRECTORY, so the files may stay root-only, and the
  # daemon resolves the credential name there. These are the set ones among
  # single settings, by credential name and setting path.
  settingCredentials = lib.filter (credential: credential.file != null) (
    map (credential: credential // { file = lib.attrByPath credential.setting null cfg.settings; }) [
      {
        name = "ts-auth-key";
        setting = [
          "tailscale"
          "auth_key_file"
        ];
      }
      {
        name = "ts-apps-auth-key";
        setting = [
          "ingress"
          "private"
          "auth_key_file"
        ];
      }
      {
        name = "ts-services-oauth-secret";
        setting = [
          "ingress"
          "private"
          "services"
          "oauth_client_secret_file"
        ];
      }
      {
        name = "cloudflared-tunnel";
        setting = [
          "ingress"
          "tunnel"
          "credentials_file"
        ];
      }
      {
        name = "github-app-key";
        setting = [
          "github"
          "app"
          "private_key_file"
        ];
      }
      {
        name = "github-webhook-secret";
        setting = [
          "github"
          "app"
          "webhook_secret_file"
        ];
      }
      {
        name = "otlp-headers";
        setting = [
          "telemetry"
          "headers_file"
        ];
      }
    ]
  );
  providers = cfg.settings.dns.providers;
  # Credential files of a DNS provider, by setting name.
  dnsFiles =
    provider: lib.filterAttrs (name: value: lib.hasSuffix "_file" name && value != null) provider;
  dnsCredential = index: setting: "dns-${toString index}-${lib.removeSuffix "_file" setting}";
  destinations = cfg.settings.notifications.destinations;
  destinationCredential = destination: "notification-${destination.name}";
  sshHosts = cfg.settings.checkouts.ssh_hosts;
  sshRepositories = cfg.settings.checkouts.ssh_repositories;
  sshHostCredential = index: "ssh-repo-${toString index}";
  generatedConfiguration = (pkgs.formats.toml { }).generate "piqueld.toml" (
    lib.foldl' lib.recursiveUpdate (withoutNulls (removeAttrs cfg.settings [ "notifications" ])) (
      [
        (lib.optionalAttrs (cfg.daemonSettings != { }) { settings = cfg.daemonSettings; })
        (lib.optionalAttrs (destinations != [ ]) {
          notifications.destinations = map (
            destination: withoutNulls (destination // { url_file = destinationCredential destination; })
          ) destinations;
        })
        {
          server.data_dir = cfg.dataDir;
          server.runtime_dir = cfg.runtimeDir;
          dns.providers = lib.imap0 (
            index: provider:
            withoutNulls (
              provider // lib.mapAttrs (setting: _: dnsCredential index setting) (dnsFiles provider)
            )
          ) providers;
          checkouts.ssh_repositories = lib.imap0 (
            index: host: host // { private_key_file = sshHostCredential index; }
          ) sshRepositories;
        }
      ]
      ++ map (credential: lib.setAttrByPath credential.setting credential.name) settingCredentials
    )
  );
  # The builds `piqueld update` installs in the managed mode, with `current`
  # and `previous` links, which the daemon and `piqueld update` find through
  # PIQUELD_MANAGED_BUILDS (crate::updater::MANAGED_BUILDS), and the
  # package's piqueld, for its restore, through PIQUELD_MANAGED_PACKAGE.
  builds = "/var/lib/piqueld-builds";
  # Runs `binary` from the build piqueld's updater installed, or from the
  # package before the first update, after a rollback past it, and while the
  # installed build rejects this module's configuration, such as a setting
  # newer than the build, or is older than the package, such as after a flake
  # update; the package's `piqueld managed-build` chooses. A package without
  # `binary`, such as the API-only daemon's without piquelctl, leaves it to
  # `fallback`.
  launch =
    binary: fallback:
    pkgs.writeShellScriptBin binary ''
      export PIQUELD_MANAGED_BUILDS=${builds}
      export PIQUELD_MANAGED_PACKAGE=${cfg.package}/bin/piqueld
      build=$(${cfg.package}/bin/piqueld --config ${configuration} managed-build ${
        # The daemon's journal says why; piquelctl stays quiet.
        lib.optionalString (binary != "piqueld") "2>/dev/null"
      }) || build=${cfg.package}/bin
      [ -x "$build/${binary}" ] || build=${fallback}/bin
      if [ ! -x "$build/${binary}" ]; then
        echo "${binary} isn't installed: services.piqueld.package has none; enable programs.piquelctl" >&2
        exit 127
      fi
      exec "$build/${binary}" "$@"
    '';
  launchers = pkgs.symlinkJoin {
    name = "piqueld-launchers";
    paths = [
      (launch "piqueld" cfg.package)
    ]
    ++ lib.optional (lib.attrByPath [ "programs" "piquelctl" "enable" ] true config) (
      launch "piquelctl" (lib.attrByPath [ "programs" "piquelctl" "package" ] cfg.package config)
    );
  };
  daemon = if cfg.managedUpdates then "${launchers}/bin/piqueld" else "${cfg.package}/bin/piqueld";
  # `piqueld check-config` reads no credentials and touches nothing on the
  # host, so an invalid setting fails the system build instead of the service.
  configuration =
    if cfg.checkConfig then
      pkgs.runCommand "piqueld.toml" { } ''
        ${cfg.package}/bin/piqueld check-config --config ${generatedConfiguration}
        cp ${generatedConfiguration} $out
      ''
    else
      generatedConfiguration;
in
{
  imports = [
    (lib.mkRemovedOptionModule [
      "services"
      "piqueld"
      "notificationDestinationsFile"
    ] "Use services.piqueld.settings.notifications.destinations, `piquelctl notification` or the dashboard.")
    (lib.mkRenamedOptionModule
      [
        "services"
        "piqueld"
        "rollBack"
      ]
      [
        "services"
        "piqueld"
        "restoreCompatible"
      ]
    )
  ];
  options.services.piqueld = {
    enable = lib.mkEnableOption "the piqueld control plane";
    package = lib.mkOption {
      type = lib.types.package;
      description = "Daemon package, optionally with its embedded dashboard.";
    };
    dataDir = lib.mkOption {
      type = lib.types.str;
      default = "/var/lib/piqueld";
      description = "Private state directory below /var/lib; contains the database and user data. It can't contain `:` or `,`, which Docker reads as separators when piqueld mounts it into the ingress containers.";
    };
    runtimeDir = lib.mkOption {
      type = lib.types.str;
      default = "/run/piqueld";
      description = "Runtime directory below /run containing piqueld.sock. Group members can connect; account authentication is still required.";
    };
    managedUpdates = lib.mkOption {
      type = lib.types.bool;
      default = false;
      description = "Let piqueld install its own updates, from the dashboard or `piquelctl update apply`, without rebuilding the system: its updater keeps release builds in ${builds}, and the service runs the current one, or the package before the first update. The configuration still comes from this module, and the channel from the daemon setting `updates.channel`. The running version then follows the flake only when the package is newer than the installed build.";
    };
    swarmInterface = lib.mkOption {
      type = lib.types.str;
      default = "tailscale0";
      description = "Network interface the other machines reach this host's Swarm over, the one settings.docker.swarm_address belongs to. With settings.docker.swarm_address set, the firewall opens the Swarm's ports on this interface only.";
    };
    checkConfig = lib.mkOption {
      type = lib.types.bool;
      default = true;
      description = "Validate the generated configuration with `piqueld check-config` while building the system. Disable it when the package cannot run on the build machine, such as when cross-compiling.";
    };
    restoreCompatible = lib.mkOption {
      type = lib.types.bool;
      default = false;
      description = "Before each start, run `piqueld restore-compatible` as the service user: when a newer piqueld has updated the database, it restores the newest backup the piqueld about to start can open (this package, or with `managedUpdates` the build it runs), moving the state it replaces into `dataDir`'s `rolled-back-<time>` directory, so the daemon starts after a system rollback. Restoring undoes every change made since the backup. It only covers rolling back to a generation that enables it too.";
    };
    settings = lib.mkOption {
      type = lib.types.submodule [
        {
          options = {
            server.listen_mode = lib.mkOption {
              type = lib.types.enum [
                "off"
                "localhost"
              ];
              default = "off";
              description = "Serve plain HTTP on loopback or leave it off. Use a tailnet node for remote HTTPS.";
            };
            server.allowed_hosts = lib.mkOption {
              type = lib.types.listOf lib.types.str;
              default = [ ];
              description = "Additional trusted DNS hostnames for HTTP requests, without schemes or ports. IP literals and localhost are always allowed.";
            };
            server.port = lib.mkOption {
              type = lib.types.ints.between 1 65535;
              default = 7845;
              description = "Shared HTTP port for all selected IPv4 and IPv6 addresses.";
            };
            auth.public_url = lib.mkOption {
              type = lib.types.nullOr lib.types.str;
              default = null;
              description = "Canonical HTTPS website origin for passkeys; HTTP localhost is allowed for development. Defaults to https://<ingress.private.dashboard_hostname> when one is set, then to the tailnet node's HTTPS URL when tailscale.enabled is true, then to the address chosen during onboarding, otherwise http://localhost:<server.port>.";
            };
            tailscale.enabled = lib.mkOption {
              type = lib.types.nullOr lib.types.bool;
              default = null;
              description = "Join the tailnet as a dedicated node and serve the website over HTTPS on its https_port, with a tailnet-issued certificate. Requires HTTPS certificates to be enabled for the tailnet. false turns the node off, and keeps one saved in the dashboard or with `piquelctl tailnet connect` stopped; piqueld refuses to start while nothing but the node serves the dashboard. Leave null to manage the node there.";
            };
            tailscale.hostname = lib.mkOption {
              type = nodeName;
              default = "piqueld";
              description = "Node name, which becomes <hostname>.<tailnet>.ts.net.";
            };
            tailscale.auth_key_file = credentialFile "Host file with a Tailscale auth key for the node's first login" " The key is used only for the first login. Remove this setting before removing the file.";
            tailscale.https_port = lib.mkOption {
              type = lib.types.ints.between 1 65535;
              default = 443;
              description = "Node port serving the website over HTTPS.";
            };
            docker.socket = lib.mkOption {
              type = absolutePath;
              default = "/var/run/docker.sock";
              description = "Absolute path to the Docker Engine Unix socket.";
            };
            docker.auto_initialize_swarm = lib.mkOption {
              type = lib.types.bool;
              default = true;
              description = "Initialize an inactive Docker Engine as a Swarm manager, on docker.swarm_address.";
            };
            docker.swarm_address = lib.mkOption {
              type = lib.types.nullOr lib.types.str;
              default = null;
              example = "100.64.0.1";
              description = "IP address this host's Swarm listens on and advertises to the other machines, such as the host's tailnet address. Null initializes the Swarm on 127.0.0.1, which no other machine can join. Swarm can't move an existing manager to another address: run `piqueld swarm recreate` with the daemon stopped to re-create the Swarm on this one. Opens the Swarm's ports on swarmInterface.";
            };
            machines = lib.mkOption {
              type = lib.types.attrsOf (
                lib.types.submodule {
                  options = {
                    docker = lib.mkOption {
                      type = lib.types.nullOr lib.types.str;
                      default = null;
                      example = "tcp://100.64.0.2:2375";
                      description = "The machine's Docker Engine, as tcp://host:port; null for host. Only this host should reach that port, over an encrypted network such as a tailnet.";
                    };
                    previews = lib.mkOption {
                      type = lib.types.nullOr (
                        lib.types.submodule {
                          options = {
                            cpu_millis = lib.mkOption {
                              type = lib.types.nullOr lib.types.ints.unsigned;
                              default = null;
                              description = "Millicores of CPU previews may reserve on it. Null for no limit.";
                            };
                            memory_bytes = lib.mkOption {
                              type = lib.types.nullOr lib.types.ints.unsigned;
                              default = null;
                              description = "Bytes of memory previews may reserve on it. Null for no limit.";
                            };
                            previews = lib.mkOption {
                              type = lib.types.nullOr lib.types.ints.unsigned;
                              default = null;
                              description = "How many previews may run on it. Null for no limit.";
                            };
                          };
                        }
                      );
                      default = null;
                      description = "The previews role: how much previews may reserve on it. `{ }` runs previews without limits; null runs none, the host's included.";
                    };
                    priority = lib.mkOption {
                      type = lib.types.ints.between 0 65535;
                      default = 0;
                      description = "Placement prefers the active machine with the highest priority.";
                    };
                    state = lib.mkOption {
                      type = lib.types.enum [
                        "active"
                        "draining"
                        "disabled"
                      ];
                      default = "active";
                      description = "active; draining, where placement puts nothing new; or disabled, which also stops its alerts.";
                    };
                    alert = lib.mkOption {
                      type = lib.types.bool;
                      default = true;
                      description = "Whether it alerts when it's unavailable. Turn it off for a machine that's often off, such as a workstation.";
                    };
                  };
                }
              );
              default = { };
              example = {
                nixosbtw = {
                  docker = "tcp://100.64.0.2:2375";
                  previews = { };
                  priority = 10;
                  alert = false;
                };
              };
              description = "Machines by name, `host` for this host. Each is read-only in the dashboard and piquelctl, and a machine of that name saved through them is kept, unused, until this no longer declares it. You can add other machines alongside them.";
            };
            build.parallel = lib.mkOption {
              type = lib.types.nullOr (lib.types.ints.between 1 255);
              default = null;
              description = "Pin how many images build at once, on this host or the build machine: the daemon setting build.parallel. Leave unset to change it in the dashboard or with piquelctl settings, where it starts at 1. Setting daemonSettings.build.parallel too is refused.";
            };
            build.builder = lib.mkOption {
              type = lib.types.nullOr (lib.types.strMatching "(tls|tcp)://.+:[0-9]+");
              default = null;
              example = "tls://build.example.ts.net:1234";
              description = "BuildKit daemon of a build machine that builds images instead of this host, as tls://host:port: over TLS, with a certificate for that host from an authority this host trusts, as the piqueld-builder module serves it. TLS doesn't say who connects, so only this host should be able to reach that port, as with a tailnet's access rules. tcp://host:port, without TLS, is only for a daemon on this host's loopback. Requires build.repository. Together they pin the build machine, which piquelctl builder connect and the API then can't change. When both are null, the build machine connected through the API applies, else images build on this host.";
            };
            build.repository = lib.mkOption {
              type = lib.types.nullOr lib.types.str;
              default = null;
              description = "Image repository the build machine pushes to and this host pulls from, as registry-host[:port]/path without a tag. Docker requires HTTPS of a registry on another machine. It takes no credentials, so only this host and the build machine should be able to reach it. Requires build.builder.";
            };
            ingress.enabled = lib.mkOption {
              type = lib.types.nullOr lib.types.bool;
              default = null;
              description = "Former form of daemonSettings.ingress.public: pin public traffic on or off. false also pins private traffic off unless daemonSettings.ingress.private is set. Leave unset to manage it in the dashboard or with piquelctl settings. Setting daemonSettings.ingress.public too is refused.";
            };
            ingress.public_addresses = lib.mkOption {
              type = lib.types.nullOr (lib.types.listOf lib.types.str);
              default = null;
              example = [
                "203.0.113.10"
                "2001:db8::10"
              ];
              description = "This server's public IPv4 and IPv6 addresses. Where a DNS provider sets manage_records, direct public routes get A/AAAA records to them; without any, those records stay manual. Unused in tunnel mode. Setting it, even to [ ], pins it; when null, the addresses saved in Settings or with `piquelctl dns addresses set` apply.";
            };
            ingress.acme.directory = lib.mkOption {
              type = lib.types.nullOr (lib.types.strMatching "https://.+");
              default = null;
              example = "https://acme-staging-v02.api.letsencrypt.org/directory";
              description = "ACME directory piqueld orders DNS-01 certificates from. Setting it pins it; when null, the directory saved in Settings or with `piquelctl dns acme set` applies, else Let's Encrypt's production CA.";
            };
            ingress.acme.email = lib.mkOption {
              type = lib.types.nullOr lib.types.str;
              default = null;
              description = "ACME account contact address, given to the CA each time piqueld opens its account: at the first order after it starts, and when the settings change. Setting it pins it, and \"\" pins none; when null, the email saved in Settings or with `piquelctl dns acme set` applies.";
            };
            ingress.private.enabled = lib.mkOption {
              type = lib.types.nullOr lib.types.bool;
              default = null;
              description = "Former form of daemonSettings.ingress.private: pin private traffic on or off. Leave unset to manage it in the dashboard or with piquelctl settings. Setting daemonSettings.ingress.private too is refused.";
            };
            ingress.private.hostname = lib.mkOption {
              type = lib.types.nullOr nodeName;
              default = null;
              example = "piqueld-apps";
              description = "Pin the apps node's name, which becomes <hostname>.<tailnet>.ts.net: the daemon setting ingress.apps_hostname. Must differ from tailscale.hostname. Leave unset to change it in the dashboard or with piquelctl settings, where it starts as piqueld-apps. Setting daemonSettings.ingress.apps_hostname too is refused.";
            };
            ingress.private.dashboard_hostname = lib.mkOption {
              type = lib.types.nullOr lib.types.str;
              default = null;
              example = "dashboard.example.com";
              description = "Private hostname on which the gateway serves piqueld's website (dashboard and API) to the tailnet, with a DNS-01 certificate. It gets a private route's DNS records, managed when a provider sets manage_records, applications may not route it or its subdomains, and an unset auth.public_url becomes its HTTPS origin. Requires private traffic, daemonSettings.ingress.private. Restart piqueld to apply.";
            };
            ingress.private.auth_key_file = credentialFile "Host file with a Tailscale auth key for the apps node's first login" " Without one, use automatic tagged login or the login link in Settings.";
            ingress.private.services.oauth_client_id = lib.mkOption {
              type = lib.types.nullOr lib.types.str;
              default = null;
              description = "Tailscale OAuth client ID with write access to Services and Devices Core (devices:core) for Service management and host approval. Grant Auth Keys write access for automatic apps node login. Set with oauth_client_secret_file. Restart piqueld to apply.";
            };
            ingress.private.services.oauth_client_secret_file = credentialFile "Host file with the Tailscale OAuth client secret (`tskey-client-…`) for automatic Tailscale Service creation" " Set with oauth_client_id.";
            ingress.private.services.tag = lib.mkOption {
              type = lib.types.nullOr (lib.types.strMatching "tag:[A-Za-z][A-Za-z0-9-]*");
              default = null;
              example = "tag:piqueld-service";
              description = "Tailscale ACL tag for Services piqueld creates and for the one-use key that registers the apps node. Omit to manage login yourself.";
            };
            ingress.tunnel.enabled = lib.mkOption {
              type = lib.types.nullOr lib.types.bool;
              default = null;
              description = "Serve public routes through a locally managed Cloudflare Tunnel instead of ports 80/443, which are then closed. Each public hostname needs a proxied CNAME to <tunnel-id>.cfargotunnel.com. false turns the tunnel off: one saved in the dashboard or with `piquelctl tunnel` stays saved, and while it is selected, public routes aren't served and the ports stay closed. Leave null to manage the tunnel there. Restart piqueld to apply.";
            };
            ingress.tunnel.credentials_file = credentialFile "Host file with the tunnel's credentials, from `cloudflared tunnel create`" " Required while the tunnel is enabled.";
            ingress.webhook_hostname = lib.mkOption {
              type = lib.types.nullOr lib.types.str;
              default = null;
              example = "hooks.example.com";
              description = "Public hostname on which the gateway forwards GitHub push webhooks, and only them, to piqueld, for applications whose repository syncs with `webhook`. It gets a public route's DNS records, managed when a provider sets manage_records, and applications may not route it or its subdomains. Without public traffic, the daemon still serves the webhook socket for another proxy running as its user. When null, the hostname set in Settings or with `piquelctl addresses set-webhook` applies. Restart piqueld to apply.";
            };
            ingress.mcp_hostname = lib.mkOption {
              type = lib.types.nullOr lib.types.str;
              default = null;
              example = "mcp.example.com";
              description = "Public hostname on which the gateway forwards piqueld's MCP endpoint and its OAuth discovery, and only them, to piqueld, so MCP clients on the internet, such as claude.ai, can connect. It gets a public route's DNS records, managed when a provider sets manage_records, and applications may not route it or its subdomains. Without public traffic, the daemon still serves the MCP socket for another proxy running as its user. Restart piqueld to apply.";
            };
            dns.providers = lib.mkOption {
              type = lib.types.listOf (
                lib.types.submodule {
                  options = {
                    name = lib.mkOption {
                      type = lib.types.nullOr (lib.types.strMatching "[a-z]([a-z0-9-]{0,61}[a-z0-9])?");
                      default = null;
                      example = "cloudflare";
                      description = "Unique name of the account. With one, piqueld can also manage a Cloudflare Tunnel with a Cloudflare account, and an account of that name stored through the dashboard or piquelctl is kept, unused, until this list no longer declares it. When null, the account serves DNS only.";
                    };
                    kind = lib.mkOption {
                      type = lib.types.enum [
                        "cloudflare"
                        "ovh"
                      ];
                      description = "Provider API.";
                    };
                    api_token_file = credentialFile "Cloudflare: host file with an API token scoped to Zone:Read and DNS:Edit" "";
                    endpoint = lib.mkOption {
                      type = lib.types.nullOr (
                        lib.types.enum [
                          "ovh-eu"
                          "ovh-ca"
                          "ovh-us"
                        ]
                      );
                      default = null;
                      description = "OVH: API region of the account.";
                    };
                    application_key_file = credentialFile "OVH: host file with the application key" "";
                    application_secret_file = credentialFile "OVH: host file with the application secret" "";
                    consumer_key_file = credentialFile "OVH: host file with the consumer key" "";
                    manage_records = lib.mkOption {
                      type = lib.types.bool;
                      default = false;
                      description = "Create, update and delete routes' A/AAAA/CNAME records in this provider's zones. Off by default, so its zones stay manual.";
                    };
                  };
                }
              );
              default = [ ];
              description = "DNS provider accounts piqueld uses for DNS-01 certificates and, with manage_records, routes' DNS records. Cloudflare needs api_token_file; OVH needs endpoint and the three OVH files. These providers are read-only in the dashboard and piquelctl. You can add other accounts alongside them.";
            };
            notifications.destinations = lib.mkOption {
              type = lib.types.listOf (
                lib.types.submodule {
                  options = {
                    name = lib.mkOption {
                      type = lib.types.strMatching "[a-z]([a-z0-9-]{0,61}[a-z0-9])?";
                      description = "Unique name of the destination, such as `ops`.";
                    };
                    kind = lib.mkOption {
                      type = lib.types.enum [
                        "json"
                        "discord"
                        "slack"
                      ];
                      default = "json";
                      description = "Payload format.";
                    };
                    url_file = lib.mkOption {
                      type = absolutePath;
                      description = "Host file with the webhook URL, such as an agenix secret, passed to piqueld as a systemd credential.";
                    };
                    enabled = lib.mkOption {
                      type = lib.types.nullOr lib.types.bool;
                      default = null;
                      description = "Whether it receives notifications. Null leaves piqueld's default: enabled.";
                    };
                    categories = lib.mkOption {
                      type = lib.types.nullOr (lib.types.listOf lib.types.str);
                      default = null;
                      example = [
                        "build_failures"
                        "deployment_failures"
                        "recovery"
                      ];
                      description = "Categories it receives. Null receives every category but deployment_succeeded; an empty list receives none.";
                    };
                    messages = lib.mkOption {
                      type = lib.types.nullOr (lib.types.attrsOf lib.types.str);
                      default = null;
                      description = "Text sent with each notification of a category, by category, such as a Discord role mention. Each category must be received.";
                    };
                    applications = lib.mkOption {
                      type = lib.types.nullOr (lib.types.listOf lib.types.str);
                      default = null;
                      description = "Application IDs it receives notifications about. Null receives every application; an empty list only daemon-wide notifications.";
                    };
                    previews = lib.mkOption {
                      type = lib.types.nullOr lib.types.bool;
                      default = null;
                      description = "Whether it receives notifications about previews. Null leaves piqueld's default: no.";
                    };
                  };
                }
              );
              default = [ ];
              description = "Notification destinations. Each pins the destination of its name: the dashboard and piquelctl can't change it, and one of that name saved through them is kept, unused, until this list no longer declares it.";
            };
            checkouts.ssh_hosts = lib.mkOption {
              type = lib.types.listOf (
                lib.types.submodule {
                  options = {
                    host = lib.mkOption {
                      type = lib.types.strMatching "[a-z0-9.-]+(:[1-9][0-9]*)?";
                      example = "github.com";
                      description = "Host Git reaches repositories on over SSH, with `:port` for another port than 22.";
                    };
                    host_keys = lib.mkOption {
                      type = lib.types.nonEmptyListOf lib.types.str;
                      example = [ "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl" ];
                      description = "Host keys Git trusts on the host, `<type> <base64>` as `ssh-keyscan` prints them after the host name. Compare their fingerprints with the ones the host publishes.";
                    };
                  };
                }
              );
              default = [ ];
              description = "Verified server keys shared by repositories on each SSH host and port.";
            };
            checkouts.ssh_repositories = lib.mkOption {
              type = lib.types.listOf (
                lib.types.submodule {
                  options = {
                    repository = lib.mkOption {
                      type = lib.types.str;
                      example = "git@github.com:example/notes.git";
                      description = "SSH repository URL on a host listed in checkouts.ssh_hosts.";
                    };
                    private_key_file = lib.mkOption {
                      type = absolutePath;
                      description = "Host file with the repository's OpenSSH deploy key without a passphrase, passed as a systemd credential.";
                    };
                  };
                }
              );
              default = [ ];
              description = "Deploy keys pinned per repository. Removing a pin restores any saved deploy key.";
            };
            github.app = lib.mkOption {
              type = lib.types.nullOr (
                lib.types.submodule {
                  options = {
                    id = lib.mkOption {
                      type = lib.types.ints.positive;
                      description = "The app's ID, under About on its settings page on GitHub.";
                    };
                    slug = lib.mkOption {
                      type = lib.types.strMatching "[a-z0-9-]+";
                      description = "The app's name in its URLs, as in https://github.com/apps/<slug>.";
                    };
                    owner = lib.mkOption {
                      type = lib.types.str;
                      description = "The account or organization owning the app.";
                    };
                    organization = lib.mkOption {
                      type = lib.types.bool;
                      default = false;
                      description = "Whether owner is an organization.";
                    };
                    private_key_file = lib.mkOption {
                      type = absolutePath;
                      description = "Host file with one of the app's unencrypted RSA private keys, in PEM, such as an agenix secret, passed to piqueld as the github-app-key systemd credential.";
                    };
                    webhook_secret_file = credentialFile "Host file with the app's webhook secret, to receive the pushes it reports" " Without it, piqueld refuses them and only reads repositories.";
                  };
                }
              );
              default = null;
              description = "Use an existing GitHub App and keep its installations. The dashboard and piquelctl can delete the saved app credentials while this is set. Setting it back to null restores any saved app.";
            };
            checkouts.max_bytes = lib.mkOption {
              type = lib.types.nullOr lib.types.ints.positive;
              default = null;
              description = "Pin the most bytes all Git checkouts, history and working tree, may take at once: the daemon setting checkouts.max_bytes. Leave unset to change it in the dashboard or with piquelctl settings, where it starts at 4294967296 (4 GiB). Setting daemonSettings.checkouts.max_bytes too is refused.";
            };
            updates.feed_url = lib.mkOption {
              type = lib.types.strMatching "https?://.+";
              default = "https://raw.githubusercontent.com/sourceorigin-dev/piqueld/channels";
              description = "Directory holding the release channels' feeds, `stable.json` and `nightly.json`, such as a mirror's. The daemon settings `updates.check` and `updates.channel` choose whether piqueld checks, and which channel.";
            };
            telemetry.endpoint = lib.mkOption {
              type = lib.types.nullOr (lib.types.strMatching "(https?://|unix:///).+");
              default = null;
              example = "unix:///run/otel/otlp.sock";
              description = "OTLP/gRPC collector receiving the daemon's traces, metrics and logs: https://host:port, http://host:port, or unix:///path. Setting it pins the collector; null leaves it to the dashboard and `piquelctl telemetry set`.";
            };
            telemetry.headers_file = credentialFile "Host file with gRPC headers for the collector, one `name: value` per line (such as `authorization: Bearer …`)" "";
            telemetry.containers = lib.mkOption {
              type = lib.types.nullOr lib.types.bool;
              default = null;
              description = "Pin whether the stdout/stderr and resource usage of every container piqueld runs are exported too, to the endpoint and to granted receiving services: the daemon setting telemetry.containers. false pins it off. Leave unset to change it in the dashboard or with piquelctl settings, where it starts on. Setting daemonSettings.telemetry.containers too is refused.";
            };
          };
        }
      ];
      default = { };
      description = "Typed daemon TOML settings. dataDir and runtimeDir control server.data_dir and server.runtime_dir. These settings enter the Nix store, so give credentials through the `_file` variants.";
    };
    daemonSettings = lib.mkOption {
      type = lib.types.attrsOf (
        lib.types.attrsOf (
          lib.types.oneOf [
            lib.types.bool
            lib.types.ints.unsigned
            lib.types.str
          ]
        )
      );
      default = { };
      example = {
        retention.audit_days = 730;
        previews.max_total = 50;
      };
      description = "Daemon settings to pin, by section and setting, as the daemon settings reference names them, written to the configuration file's [settings] table. A setting set here can't be changed from the dashboard, piquelctl or the API; the others still can. \"none\" pins a setting that allows no limit, such as auth.max_token_days, to none. `piqueld check-config` checks each value, so an unknown setting or a value it doesn't take fails the build.";
    };
  };
  config = lib.mkIf cfg.enable {
    assertions = [
      {
        assertion = lib.allUnique (map (entry: entry.repository) sshRepositories);
        message = "services.piqueld.settings.checkouts.ssh_repositories: each repository may appear once";
      }
      {
        assertion = lib.allUnique (map (entry: entry.host) sshHosts);
        message = "services.piqueld.settings.checkouts.ssh_hosts: each host may appear once";
      }
      {
        assertion = lib.allUnique (map (destination: destination.name) destinations);
        message = "services.piqueld.settings.notifications.destinations: each name may appear once";
      }
      {
        assertion = dedicatedBelow "/var/lib/" cfg.dataDir;
        message = "services.piqueld.dataDir must be a dedicated directory below /var/lib";
      }
      {
        assertion = !(lib.hasInfix ":" cfg.dataDir || lib.hasInfix "," cfg.dataDir);
        message = "services.piqueld.dataDir must not contain ':' or ','";
      }
      {
        assertion = cfg.managedUpdates -> pkgs.stdenv.hostPlatform.system == "x86_64-linux";
        message = "services.piqueld.managedUpdates installs release builds, which exist only for x86_64-linux";
      }
      {
        assertion = cfg.managedUpdates -> cfg.runtimeDir == "/run/piqueld";
        message = "services.piqueld.managedUpdates needs the default runtimeDir, /run/piqueld, where its updater takes requests";
      }
      {
        assertion =
          cfg.managedUpdates
          -> !(
            cfg.dataDir == builds
            || lib.hasPrefix "${builds}/" cfg.dataDir
            || lib.hasPrefix "${cfg.dataDir}/" builds
          );
        message = "services.piqueld.managedUpdates keeps builds in ${builds}, which dataDir must not be in, nor contain";
      }
      {
        assertion = dedicatedBelow "/run/" cfg.runtimeDir;
        message = "services.piqueld.runtimeDir must be a dedicated directory below /run";
      }
      {
        assertion = (cfg.settings.build.builder == null) == (cfg.settings.build.repository == null);
        message = "services.piqueld.settings.build needs both builder and repository, or neither";
      }
      {
        assertion = tunnel.enabled == true -> tunnel.credentials_file != null;
        message = "services.piqueld.settings.ingress.tunnel.credentials_file is required while the tunnel is enabled";
      }
      {
        assertion =
          (cfg.settings.ingress.private.services.oauth_client_id == null)
          == (cfg.settings.ingress.private.services.oauth_client_secret_file == null);
        message = "services.piqueld.settings.ingress.private.services needs both oauth_client_id and oauth_client_secret_file, or neither";
      }
      {
        assertion =
          cfg.settings.ingress.private.services.tag != null
          -> cfg.settings.ingress.private.services.oauth_client_id != null;
        message = "services.piqueld.settings.ingress.private.services.tag requires oauth_client_id and oauth_client_secret_file";
      }
      {
        assertion = lib.allUnique (
          lib.filter (name: name != null) (map (provider: provider.name) providers)
        );
        message = "services.piqueld.settings.dns.providers: each name may appear once";
      }
      {
        assertion = lib.all (
          provider:
          let
            ovh = [
              provider.endpoint
              provider.application_key_file
              provider.application_secret_file
              provider.consumer_key_file
            ];
          in
          if provider.kind == "cloudflare" then
            provider.api_token_file != null && lib.all (value: value == null) ovh
          else
            provider.api_token_file == null && lib.all (value: value != null) ovh
        ) providers;
        message = "services.piqueld.settings.dns.providers: cloudflare needs only api_token_file; ovh needs only endpoint, application_key_file, application_secret_file and consumer_key_file";
      }
    ];
    # One-shot commands, such as `piqueld restore`, run outside the unit; in
    # the managed mode, `piqueld` is the build that runs.
    environment.systemPackages = [
      cfg.package
    ]
    ++ lib.optional cfg.managedUpdates (lib.hiPrio launchers);
    # The Swarm's manager API, node gossip and overlay traffic, for the
    # other machines.
    networking.firewall.interfaces = lib.mkIf (cfg.settings.docker.swarm_address != null) {
      ${cfg.swarmInterface} = {
        allowedTCPPorts = [
          2377
          7946
        ];
        allowedUDPPorts = [
          7946
          4789
        ];
      };
    };
    users.groups.piqueld = { };
    # Declared here too, so the unit's group exists while a host runs its
    # Docker Engine some other way.
    users.groups.docker = { };
    users.users.piqueld = {
      isSystemUser = true;
      group = "piqueld";
      extraGroups = [ "docker" ];
      home = cfg.dataDir;
    };
    # A default, so a host can run its Docker Engine some other way and point
    # settings.docker.socket at it.
    virtualisation.docker.enable = lib.mkDefault true;
    # apps/piqueld/piqueld.service is this unit for hosts without NixOS;
    # keep the two in step.
    systemd.services.piqueld = {
      description = "piqueld application control plane";
      wantedBy = [ "multi-user.target" ];
      after = [ "docker.service" ];
      # Wanted, not required: piqueld serves its API while Docker is down
      # and starts deploying once it is back, so a Docker failure or restart
      # must not stop it.
      wants = [ "docker.service" ];
      path = [
        pkgs.git
        pkgs.openssh
        pkgs.docker-client
        # The tailnet node runs its own tailscaled, whether enabled in the
        # configuration file or connected through the API, and the CLI logs it
        # in and changes its Serve configuration. piqueld reads every
        # tailscaled's state, and identifies tailnet clients, through its socket.
        config.services.tailscale.package
      ];
      serviceConfig = {
        ExecStart = "${daemon} --config ${configuration}";
        # As the service user, not root (`+`): the data directory must
        # belong to whoever runs it, and so must the files it restores. The
        # same piqueld as ExecStart, which managed updates choose, decides
        # whether the database is too new for it.
        ExecStartPre = lib.mkIf cfg.restoreCompatible "${daemon} --config ${configuration} restore-compatible";
        # The unit is Type=simple, so the start timeout only covers
        # ExecStartPre: room for copying and checking a large database.
        TimeoutStartSec = lib.mkIf cfg.restoreCompatible "15min";
        LoadCredential =
          map (credential: "${credential.name}:${credential.file}") settingCredentials
          ++ lib.concatLists (
            lib.imap0 (
              index: provider:
              lib.mapAttrsToList (setting: path: "${dnsCredential index setting}:${path}") (dnsFiles provider)
            ) providers
          )
          ++ map (destination: "${destinationCredential destination}:${destination.url_file}") destinations
          ++ lib.imap0 (index: host: "${sshHostCredential index}:${host.private_key_file}") sshRepositories;
        User = "piqueld";
        Group = "piqueld";
        SupplementaryGroups = [ "docker" ];
        StateDirectory = lib.removePrefix "/var/lib/" cfg.dataDir;
        StateDirectoryMode = "0700";
        RuntimeDirectory = lib.removePrefix "/run/" cfg.runtimeDir;
        RuntimeDirectoryMode = "0750";
        UMask = "0077";
        Restart = "on-failure";
        RestartForceExitStatus = "75";
        SuccessExitStatus = "75";
        RestartSec = "5s";
        TimeoutStopSec = "180s";
        NoNewPrivileges = true;
        PrivateTmp = true;
        ProtectSystem = "strict";
        ProtectHome = true;
        ProtectKernelTunables = true;
        ProtectKernelModules = true;
        ProtectControlGroups = true;
        RestrictSUIDSGID = true;
        ReadWritePaths = [
          cfg.dataDir
          cfg.runtimeDir
        ];
      };
    };

    # The managed mode's updater: the daemon, which can't change the host,
    # asks for an update or rollback through a request file, and this path
    # unit runs `piqueld update` as root; apps/piqueld/piqueld-update.* are
    # these units for hosts without NixOS.
    systemd.tmpfiles.rules = lib.mkIf cfg.managedUpdates [ "d ${builds} 0755 root root -" ];
    # `piqueld update` on the host reads the configuration from here.
    environment.etc."piqueld/config.toml" = lib.mkIf cfg.managedUpdates { source = configuration; };
    systemd.paths.piqueld-update = lib.mkIf cfg.managedUpdates {
      description = "Watch for piqueld update requests";
      wantedBy = [ "multi-user.target" ];
      pathConfig = {
        PathExists = "${cfg.runtimeDir}/update-request";
        Unit = "piqueld-update.service";
      };
    };
    systemd.services.piqueld-update = lib.mkIf cfg.managedUpdates {
      description = "Apply a piqueld update requested through its API";
      # setpriv runs the restore after a failed update as piqueld's user.
      path = [
        pkgs.gnutar
        pkgs.gzip
        pkgs.util-linux
        config.systemd.package
      ];
      serviceConfig = {
        Type = "oneshot";
        ExecStart = "${daemon} --config ${configuration} update --request ${cfg.runtimeDir}/update-request";
      };
    };
  };
}
