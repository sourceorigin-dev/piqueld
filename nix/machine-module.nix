# A machine for piqueld (see docs/user/operations/machines.md): it joins a
# piqueld host's Swarm as a worker, and serves its Docker Engine to the host
# on its tailnet name, where the host adds it with `piquelctl machine set`.
#
# The engine takes no credentials and controls the machine. It listens on
# loopback, and Tailscale Serve exposes it on the tailnet, so the tailnet's
# access rules decide who reaches it: allow only the host.
{
  config,
  lib,
  pkgs,
  ...
}:
let
  cfg = config.services.piqueld-machine;
  serve = import ./tailnet-serve.nix {
    inherit pkgs;
    tailscale = lib.getExe config.services.tailscale.package;
  };
  # Swarm's ports between nodes: node gossip, and overlay traffic. The
  # manager's API, 2377, is the host's.
  gossipPort = 7946;
  overlayPort = 4789;
  swarmPort = 2377;
in
{
  options.services.piqueld-machine = {
    enable = lib.mkEnableOption "a machine that joins a piqueld host's Swarm, reached as `docker = \"tcp://<tailnet name>:<port>\"`";
    manager = lib.mkOption {
      type = lib.types.str;
      example = "100.64.0.1";
      description = "The piqueld host's docker.swarm_address, where this machine joins its Swarm.";
    };
    address = lib.mkOption {
      type = lib.types.str;
      example = "100.64.0.2";
      description = "This machine's tailnet IP address, which it advertises to the Swarm.";
    };
    interface = lib.mkOption {
      type = lib.types.str;
      default = "tailscale0";
      description = "The network interface of address. The firewall opens Swarm's ports between nodes on it only.";
    };
    port = lib.mkOption {
      type = lib.types.port;
      default = 2375;
      description = "Port the Docker Engine listens on, on loopback and on the machine's tailnet name.";
    };
    joinTokenFile = lib.mkOption {
      type = lib.types.strMatching "/.+";
      example = "/run/agenix/piqueld-machine-token";
      description = "Host file with the Swarm's worker join token, from `docker swarm join-token --quiet worker` on the piqueld host, such as an agenix secret. It is read to join, and never again once joined.";
    };
  };

  config = lib.mkIf cfg.enable {
    assertions = [
      {
        assertion = config.services.tailscale.enable;
        message = "services.piqueld-machine serves Docker on the tailnet: enable services.tailscale";
      }
    ];
    virtualisation.docker.enable = true;
    virtualisation.docker.daemon.settings.tls = false;
    virtualisation.docker.listenOptions = [
      "/run/docker.sock"
      "tcp://127.0.0.1:${toString cfg.port}"
    ];
    networking.firewall.interfaces.${cfg.interface} = {
      allowedTCPPorts = [ gossipPort ];
      allowedUDPPorts = [
        gossipPort
        overlayPort
      ];
    };
    systemd.services.piqueld-machine-serve = serve {
      name = "the Docker Engine";
      service = "docker.service";
      inherit (cfg) port;
      tailnet = "tcp";
      local = "tcp://127.0.0.1:${toString cfg.port}";
    };
    systemd.services.piqueld-machine-join = {
      description = "Join the piqueld host's Swarm";
      wantedBy = [ "multi-user.target" ];
      requires = [ "docker.service" ];
      after = [
        "docker.service"
        "tailscaled.service"
        "network-online.target"
      ];
      wants = [ "network-online.target" ];
      path = [ config.virtualisation.docker.package ];
      serviceConfig = {
        Type = "oneshot";
        RemainAfterExit = true;
        # The tailnet may not have its address yet: try again until it does.
        Restart = "on-failure";
        RestartSec = "30s";
        LoadCredential = "join-token:${cfg.joinTokenFile}";
      };
      script = ''
        if [ "$(docker info --format '{{.Swarm.LocalNodeState}}')" != inactive ]; then
          exit 0
        fi
        docker swarm join \
          --token "$(cat "$CREDENTIALS_DIRECTORY/join-token")" \
          --advertise-addr ${cfg.address} \
          --data-path-addr ${cfg.address} \
          ${cfg.manager}:${toString swarmPort}
      '';
    };
  };
}
