# The piqueld module's managed updates: the package runs until `piqueld
# update` installs a build, which the service then runs, and a rollback that
# piquelctl asks the daemon for, which the module's update units run,
# returns to the package, which also runs instead of an older build. The
# build installed is the package's own daemon, from a directory, as the VM
# has no internet access.
{ modules }:
{ pkgs, nodes, ... }:
let
  package = nodes.machine.services.piqueld.package;
in
{
  name = "piqueld-managed";
  nodes.machine = {
    imports = modules;
    services.piqueld = {
      enable = true;
      managedUpdates = true;
      settings.server.listen_mode = "localhost";
    };
    virtualisation.diskSize = 4096;
    virtualisation.memorySize = 2048;
  };

  testScript = ''
    exe = "readlink /proc/$(systemctl show -P MainPID piqueld)/exe"

    machine.wait_for_unit("piqueld.service")
    machine.wait_until_succeeds("piquelctl status")
    machine.wait_for_unit("piqueld-update.path")

    with subtest("Before an update, the package runs"):
        machine.succeed(f"{exe} | grep -q '^/nix/store/'")

    with subtest("piqueld update installs a build and restarts the service on it"):
        machine.succeed(
            "mkdir -p /tmp/next/files"
            " && cp ${package}/bin/.piqueld-wrapped /tmp/next/files/piqueld"
            " && cp ${package}/bin/piquelctl /tmp/next/files/"
            " && echo unit > /tmp/next/files/piqueld.service"
            " && tar -czf /tmp/next/piqueld-9.9.9-x86_64-linux.tar.gz -C /tmp/next files"
            " && cd /tmp/next && sha256sum piqueld-9.9.9-x86_64-linux.tar.gz > SHA256SUMS"
        )
        machine.succeed("piqueld update --version 9.9.9 --from /tmp/next")
        machine.succeed(f"{exe} | grep -q '^/var/lib/piqueld-builds/9.9.9/'")
        machine.succeed("piquelctl status")

    with subtest("A rollback through the daemon returns to the package"):
        machine.succeed("piquelctl update status | grep 'Previous build: package'")
        machine.succeed("piquelctl update rollback")
        machine.succeed(f"{exe} | grep -q '^/nix/store/'")
        machine.succeed("piquelctl update status | grep 'rollback to the NixOS module.s package: succeeded'")
        machine.fail("piquelctl update status | grep 'Previous build'")

    with subtest("The package runs instead of an older build, which updates refuse"):
        machine.succeed(
            "cd /tmp/next && mv piqueld-9.9.9-x86_64-linux.tar.gz piqueld-0.0.1-x86_64-linux.tar.gz"
            " && sha256sum piqueld-0.0.1-x86_64-linux.tar.gz > SHA256SUMS"
        )
        refused = machine.fail("piqueld update --version 0.0.1 --from /tmp/next 2>&1")
        assert "is newer than piqueld 0.0.1" in refused, refused
        machine.succeed(
            "cp -r /var/lib/piqueld-builds/9.9.9 /var/lib/piqueld-builds/0.0.1"
            " && ln -sfn 0.0.1 /var/lib/piqueld-builds/current"
            " && ln -sfn 9.9.9 /var/lib/piqueld-builds/previous"
            " && systemctl restart piqueld"
        )
        machine.wait_until_succeeds("piquelctl status")
        machine.succeed(f"{exe} | grep -q '^/nix/store/'")
        machine.succeed("journalctl -u piqueld | grep -q 'is newer than piqueld 0.0.1'")
        machine.fail("piquelctl update status | grep 'Previous build'")
        refused = machine.fail("piqueld update rollback 2>&1")
        assert "no previous build to roll back to" in refused, refused
        machine.succeed(f"{exe} | grep -q '^/nix/store/'")
  '';
}
