# The piqueld module's managed updates, with two builds that differ: the
# package, and `next`, built as piqueld 9.9.9. The package runs until
# `piqueld update` installs a build, which the service then runs, and a
# rollback that piquelctl asks the daemon for, which the module's update units
# run, returns to the package. A system whose package is `next` runs it
# instead of an older build, and a rollback returns only to the package that
# ran. Builds come from a directory, as the VM has no internet access.
{ modules }:
{ pkgs, nodes, ... }:
let
  package = nodes.machine.services.piqueld.package;
  next = package.overrideAttrs { PIQUELD_BUILD_VERSION = "9.9.9"; };
in
{
  name = "piqueld-managed";
  nodes.machine =
    { lib, ... }:
    {
      imports = modules;
      services.piqueld = {
        enable = true;
        managedUpdates = true;
        settings.server.listen_mode = "localhost";
      };
      specialisation.next.configuration.services.piqueld.package = lib.mkForce next;
      virtualisation.diskSize = 4096;
      virtualisation.memorySize = 2048;
    };

  testScript = ''
    older = "${package.version}"
    builds = "/var/lib/piqueld-builds"

    def runs(directory, version):
        """Checks which binary the service runs, and the version its daemon reports."""
        machine.wait_until_succeeds("piquelctl status")
        exe = machine.succeed("readlink /proc/$(systemctl show -P MainPID piqueld)/exe")
        assert exe.startswith(directory + "/"), exe
        status = machine.succeed("piquelctl update status")
        assert f"piqueld {version} follows" in status, status

    def links():
        return machine.succeed(f"cd {builds} && readlink current previous || true").split()

    def switch(system):
        machine.succeed(f"/run/booted-system/{system}/bin/switch-to-configuration test")

    def refused(command, why):
        """Checks that `command` fails, saying `why`, and changes no link."""
        before = links()
        output = machine.fail(f"{command} 2>&1")
        machine.log(output)
        assert why in output, output
        assert links() == before, links()

    machine.wait_for_unit("piqueld.service")
    machine.wait_for_unit("piqueld-update.path")
    for version, build in [(older, "${package}"), ("9.9.9", "${next}")]:
        machine.succeed(
            f"mkdir -p /tmp/{version}/files && cd /tmp/{version}"
            f" && cp {build}/bin/.piqueld-wrapped files/piqueld"
            f" && cp {build}/bin/piquelctl files/ && echo unit > files/piqueld.service"
            f" && tar -czf piqueld-{version}-x86_64-linux.tar.gz files"
            f" && sha256sum piqueld-{version}-x86_64-linux.tar.gz > SHA256SUMS"
        )
    install_older = f"piqueld update --version {older} --from /tmp/{older}"
    install_next = "piqueld update --version 9.9.9 --from /tmp/9.9.9"

    with subtest("Before an update, the package runs"):
        runs("${package}", older)

    with subtest("piqueld update installs a build and restarts the service on it"):
        machine.succeed(install_next)
        runs(f"{builds}/9.9.9", "9.9.9")
        machine.wait_until_succeeds("piquelctl update status | grep 'Previous build: package'")

    with subtest("A rollback refuses a package that never ran, and changes nothing"):
        switch("specialisation/next")
        runs(f"{builds}/9.9.9", "9.9.9")
        machine.fail("piquelctl update status | grep 'Previous build'")
        for rollback in ["piqueld update rollback", "piquelctl update rollback"]:
            refused(rollback, "from ${package}/bin/piqueld to ${next}/bin/piqueld")
        runs(f"{builds}/9.9.9", "9.9.9")

    with subtest("With the system rolled back, a rollback through the daemon returns to the package"):
        switch("")
        machine.wait_until_succeeds("piquelctl update status | grep 'Previous build: package'")
        machine.succeed("piquelctl update rollback")
        runs("${package}", older)
        machine.succeed("piquelctl update status | grep 'rollback to the NixOS module.s package: succeeded'")
        machine.fail("piquelctl update status | grep 'Previous build'")

    with subtest("A newer package runs instead of the installed build"):
        machine.succeed(install_next)
        machine.succeed(install_older)
        assert links() == [older, "9.9.9"], links()
        runs(f"{builds}/{older}", older)
        switch("specialisation/next")
        runs("${next}", "9.9.9")
        machine.succeed(f"journalctl -u piqueld | grep -q 'is newer than piqueld {older}'")
        machine.fail("piquelctl update status | grep 'Previous build'")
        refused(install_older, f"is newer than piqueld {older}")
        refused("piqueld update rollback", "no previous build to roll back to")

    with subtest("A rollback returns to the newer package, which ran, not to the build it skipped"):
        machine.succeed(install_next)
        runs(f"{builds}/9.9.9", "9.9.9")
        machine.succeed("piqueld update rollback")
        runs("${next}", "9.9.9")

    with subtest("A rollback refuses a build that a package would run instead of"):
        switch("")
        machine.succeed(install_older)
        machine.succeed(install_next)
        assert links() == ["9.9.9", older], links()
        switch("specialisation/next")
        refused("piqueld update rollback", f"is newer than piqueld {older}")
        runs(f"{builds}/9.9.9", "9.9.9")
  '';
}
