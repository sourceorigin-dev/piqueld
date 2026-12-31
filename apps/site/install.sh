#!/bin/sh
# Installs piqueld on an x86_64 Linux host with systemd and Docker Engine. Run
# it as yourself:
#
#   curl -fsSL https://piqueld.dev/install.sh | sh
#
# It says what it will do and asks before changing anything. It installs the
# daemon and piquelctl from a GitHub release into /usr/local/lib/piqueld/<version>,
# linked from /usr/local/bin, and their manual pages, when it has them, from
# /usr/local/share/man, creates the piqueld user, writes
# /etc/piqueld/config.toml unless it exists, installs and (re)starts the
# piqueld systemd service, and offers to add you to the piqueld group, so that
# you run piquelctl without sudo. The steps that need root run with sudo, and
# print their command first. Afterwards, `sudo piqueld update` updates piqueld;
# running the script again works too, keeping its configuration and data. See
# https://docs.piqueld.dev/user/getting-started/install.html.
#
# Options:
#   --yes                Don't ask: install, and add the user running the
#                        script to the piqueld group. Without a terminal to
#                        ask on, the script needs it.
#   --channel CHANNEL    Install the newest build of `stable`, the default, or
#                        `nightly`, and follow that channel's updates.
#
# Environment:
#   PIQUELD_SOCKET       Local daemon socket for a custom server.runtime_dir.
#   PIQUELD_VERSION      The version to install, such as 0.1.0 or
#                        0.4.0-nightly.20261125T143012; the channel's newest
#                        build by default.
#   PIQUELD_RELEASE_URL  Where the version's release files are; its GitHub
#                        release by default. CI points it at a local build.
#
# Everything is in functions that run on the last line, so a download cut off
# midway runs nothing.

set -eu
# Debian leaves the sbin directories, with useradd and nologin, off users' PATH.
PATH=$PATH:/usr/local/sbin:/usr/sbin:/sbin
export PATH

repository=https://github.com/sourceorigin-dev/piqueld
prefix=/usr/local/bin
man=/usr/local/share/man
# Each build's directory, and the `current`, `previous` and `working` links to
# them, which `piqueld update` maintains.
builds=/usr/local/lib/piqueld
config=/etc/piqueld/config.toml
unit=/etc/systemd/system/piqueld.service
socket=${PIQUELD_SOCKET:-/run/piqueld/piqueld.sock}

say() {
    printf '%s\n' "$*"
}

fail() {
    printf 'piqueld: error: %s\n' "$*" >&2
    exit 1
}

# Points `current` at $version, and `previous` at the build that `piqueld
# update rollback` returns to: the last one `piqueld update` saw answer, which
# `working` names, else $1, the build this replaces. Removes `previous` instead
# when it names $version too. `piqueld update` then records which build answers
# again.
link_build() {
    [ "$(readlink "$builds/current" 2>/dev/null || true)" != "$version" ] || return 0
    answered=$(readlink "$builds/working" 2>/dev/null || true)
    if [ -z "$answered" ] || [ ! -x "$builds/$answered/piqueld" ]; then
        answered=$1
    fi
    if [ -n "$answered" ] && [ "$answered" != "$version" ]; then
        as_root ln -sfn "$answered" "$builds/previous"
    elif [ "$(readlink "$builds/previous" 2>/dev/null || true)" = "$version" ]; then
        as_root rm -f "$builds/previous"
    fi
    as_root ln -sfn "$version" "$builds/current"
    [ ! -L "$builds/working" ] || as_root rm -f "$builds/working"
}

# Runs a command as root, printing it first: through sudo, unless the script
# already runs as root.
as_root() {
    say "  \$ ${sudo:+sudo }$*"
    $sudo "$@"
}

# Asks a yes-or-no question on the terminal, yes by default. With --yes, the
# answer is yes.
confirm() {
    [ "$yes" = 1 ] && return
    printf '%s [Y/n] ' "$1" >/dev/tty
    # The end of input, such as Ctrl-D, is a no.
    read -r answer </dev/tty || return 1
    case "$answer" in
    "" | [Yy]*) return 0 ;;
    *) return 1 ;;
    esac
}

# Fails unless this is an x86_64 Linux host running systemd and Docker Engine,
# with the commands this script and the daemon use, and a way to ask.
check_host() {
    [ "$(uname -s)" = Linux ] || fail "piqueld runs on Linux, not $(uname -s)"
    [ "$(uname -m)" = x86_64 ] || fail "piqueld has release binaries for x86_64 only, not $(uname -m)"
    [ -d /run/systemd/system ] || fail "systemd isn't running; piqueld runs as a systemd service"
    missing=
    for command in curl tar sha256sum getent useradd usermod systemctl docker git ssh; do
        command -v "$command" >/dev/null 2>&1 || missing="$missing $command"
    done
    [ -z "$missing" ] || fail "install these commands first:$missing (git and ssh fetch your repositories)"
    # Some hosts start Docker on its socket's first use.
    systemctl is-active --quiet docker.service || systemctl is-active --quiet docker.socket ||
        fail "Docker Engine isn't running; install it from https://docs.docker.com/engine/install/ and start it"
    getent group docker >/dev/null || fail "systemd needs the docker group to grant piqueld access to Docker Engine. Check getent group docker and the group of /run/docker.sock, then repair the Docker Engine installation and rerun this script"
    if [ "$(id -u)" = 0 ]; then
        sudo=
    else
        command -v sudo >/dev/null 2>&1 || fail "run this as root, or install sudo"
        sudo=sudo
    fi
    if [ "$yes" = 0 ] && ! (: </dev/tty) 2>/dev/null; then
        fail "there's no terminal to ask on; to install without asking, run: curl -fsSL https://piqueld.dev/install.sh | sh -s -- --yes"
    fi
}

# Prints the version to install: PIQUELD_VERSION, without a leading v, the
# newest nightly's, from the nightly channel's feed, or the latest release's,
# from where GitHub redirects its latest release.
version() {
    if [ -n "${PIQUELD_VERSION:-}" ]; then
        echo "${PIQUELD_VERSION#v}"
        return
    fi
    if [ "$channel" = nightly ]; then
        feed=$(curl --proto '=https' --fail --silent --show-error --location \
            https://raw.githubusercontent.com/sourceorigin-dev/piqueld/channels/nightly.json) ||
            fail "couldn't read the nightly channel's newest build"
        nightly=$(printf '%s\n' "$feed" | sed -n 's/^ *"number": *"\([^"]*\)".*/\1/p' | head -n 1)
        [ -n "$nightly" ] || fail "the nightly channel names no build"
        echo "$nightly"
        return
    fi
    latest=$(curl --proto '=https' --fail --silent --show-error --location --head \
        --output /dev/null --write-out '%{url_effective}' "$repository/releases/latest") ||
        fail "couldn't find the latest release of piqueld"
    case "$latest" in
    */releases/tag/v*) echo "${latest##*/tag/v}" ;;
    *) fail "piqueld has no release yet" ;;
    esac
}

# Says what the script will do, and asks to go ahead. Sets `join` when the user
# running it should join the piqueld group, and `member` when they are, or will
# be, a member.
plan() {
    installed=$("$prefix/piqueld" --version 2>/dev/null || true)
    case "$installed" in
    "") say "This installs piqueld $version on this host:" ;;
    "piqueld $version") say "This reinstalls piqueld $version on this host:" ;;
    *) say "This updates $installed to piqueld $version, on this host:" ;;
    esac
    say "  - Download $archive from"
    say "    $release,"
    say "    and check it against the release's SHA256SUMS."
    say "  - Install piqueld and piquelctl to $builds/$version, linked from $prefix,"
    say "    and their manual pages, when the release has them, from $man."
    getent passwd piqueld >/dev/null ||
        say "  - Create the piqueld system user. systemd grants the service Docker access."
    if [ -e "$config" ]; then
        say "  - Keep the configuration in $config."
    else
        say "  - Write the configuration to $config, which serves"
        say "    the dashboard at http://localhost:7845 of this host."
    fi
    say "  - Install the piqueld service as $unit, and the units that"
    say "    apply the updates you ask for, then enable and (re)start them."
    if [ -e /sys/fs/selinux/enforce ] && [ ! -f "$unit.d/selinux.conf" ]; then
        say "SELinux is enabled. Check the service and container labels before connecting a domain:"
        say "  https://docs.piqueld.dev/user/getting-started/selinux.html"
    fi
    [ -z "$sudo" ] || say "Each step that needs root runs with sudo, and prints its command first."
    say
    if ! confirm "Continue?"; then
        say "Nothing was changed."
        exit 0
    fi

    join=0
    member=0
    user=$(id -un)
    if [ -n "$sudo" ]; then
        if id -nG "$user" | tr ' ' '\n' | grep -qx piqueld; then
            member=1
        else
            say
            say "Members of the piqueld group run piquelctl on this host without sudo."
            if confirm "Add $user to the piqueld group?"; then
                join=1
                member=1
            fi
        fi
    fi
    say
}

# Downloads the version's archive to the directory $1, checks it against the
# release's checksums, and unpacks it there.
fetch() {
    say "Downloading $archive"
    curl --proto '=https,file' --fail --silent --show-error --location \
        --output "$1/$archive" "$release/$archive" ||
        fail "couldn't download $release/$archive"
    curl --proto '=https,file' --fail --silent --show-error --location \
        --output "$1/SHA256SUMS" "$release/SHA256SUMS" ||
        fail "couldn't download $release/SHA256SUMS"
    (cd "$1" && grep "  $archive\$" SHA256SUMS | sha256sum --check --status) ||
        fail "$archive doesn't match the release's checksum"
    tar --extract --gzip --file "$1/$archive" --directory "$1"
}

# Writes to $1 the configuration the daemon starts with: the dashboard at
# http://localhost:7845 of this host.
default_config() {
    cat >"$1" <<'EOF'
#:schema https://raw.githubusercontent.com/sourceorigin-dev/piqueld/main/docs/piqueld-config.schema.json
# piqueld's configuration. Every setting is described at
# https://docs.piqueld.dev/user/reference/configuration-settings.html.
# Apply a change with: sudo systemctl restart piqueld

[server]
# Serves the dashboard at http://localhost:7845 of this host. To open it from
# another machine, forward the port: ssh -L 7845:localhost:7845 <host>
# For a tailnet address or your own reverse proxy instead, see
# https://docs.piqueld.dev/user/getting-started/install.html#choose-how-to-reach-the-dashboard
listen_mode = "localhost"
EOF
}

# Waits up to a minute for the daemon to answer on its socket.
wait_for_daemon() {
    say "Waiting for piqueld to start"
    attempts=0
    until $sudo "$prefix/piquelctl" --socket "$socket" status >"$work/status" 2>&1; do
        attempts=$((attempts + 1))
        if [ "$attempts" -ge 60 ] || systemctl is-failed --quiet piqueld; then
            cat "$work/status" >&2
            fail "piqueld did not answer on $socket. Check: ${sudo:+sudo }systemctl status piqueld --no-pager -l"
        fi
        sleep 1
    done
    cat "$work/status"
}

# Prints the link that sets piqueld up, or that it is set up already, then
# what else to do, with piquelctl run as the user can run it.
next_steps() {
    piquelctl=piquelctl
    # The full path: some distributions leave /usr/local/bin off sudo's PATH.
    [ -n "$sudo" ] && [ "$member" = 0 ] && piquelctl="sudo $prefix/piquelctl"
    if [ "$socket" != /run/piqueld/piqueld.sock ]; then
        say "The update units watch /run/piqueld. With a custom runtime directory, update on the host with ${sudo:+sudo }$prefix/piqueld update."
    fi
    piquelctl="$piquelctl --socket $quoted_socket"
    # Releases before 0.2.0 call the command setup-link.
    setup=setup
    "$prefix/piquelctl" setup --help >/dev/null 2>&1 || setup='setup-link'
    again=
    say
    # Releases before 0.2.0 report setup is done as an error on stderr.
    if $sudo "$prefix/piquelctl" --socket "$socket" --json "$setup" 2>&1 |
        grep -q -e '"state":"done"' -e '"code":"setup_completed"'; then
        say "piqueld $version is running, and set up already."
    else
        say "piqueld $version is running. Open this link to set it up and create your account:"
        say
        if as_root "$prefix/piquelctl" --socket "$socket" "$setup"; then
            say
            again="Print the link again with \`$piquelctl $setup\`."
        else
            say "piquelctl couldn't print the link; run \`$piquelctl $setup\` to try again."
        fi
    fi
    [ "$join" = 0 ] ||
        say "Log out and back in, so that your membership of the piqueld group applies."
    [ -z "$again" ] || say "$again"
    say "Check the installation with \`$piquelctl doctor\`."
}

main() {
    yes=0
    channel=stable chosen=
    while [ "$#" -gt 0 ]; do
        case "$1" in
        --yes | -y) yes=1 ;;
        --channel)
            [ "$#" -gt 1 ] || fail "--channel needs a channel: stable or nightly"
            channel=$2 chosen=1
            shift
            ;;
        --channel=*) channel=${1#--channel=} chosen=1 ;;
        *) fail "unknown option $1; the options are --yes and --channel" ;;
        esac
        shift
    done
    case "$channel" in
    stable | nightly) ;;
    *) fail "unknown channel $channel; the channels are stable and nightly" ;;
    esac
    check_host
    version=$(version)
    case "$version" in
    [!0-9]* | "" | *[!A-Za-z0-9.+-]*) fail "invalid release version: $version" ;;
    esac
    archive="piqueld-$version-x86_64-linux.tar.gz"
    release="${PIQUELD_RELEASE_URL:-$repository/releases/download/v$version}"
    plan

    work=$(mktemp -d)
    trap 'rm -rf "$work"' EXIT
    fetch "$work"
    files="$work/piqueld-$version-x86_64-linux"
    [ -z "$sudo" ] || say "Running the steps that need root with sudo"
    # Readable by the service's user whatever root's umask.
    as_root install -d -m 0755 "$builds" "$builds/$version"
    as_root install -m 0755 "$files/piqueld" "$files/piquelctl" "$builds/$version/"
    as_root install -m 0644 "$files/piqueld.service" "$files/LICENSE" "$builds/$version/"
    for file in piqueld.pp selinux.conf; do
        if [ -f "$files/$file" ]; then
            as_root install -m 0644 "$files/$file" "$builds/$version/"
        fi
    done
    # Older releases have no update units.
    if [ -e "$files/piqueld-update.path" ]; then
        as_root install -m 0644 "$files/piqueld-update.path" "$files/piqueld-update.service" \
            "$builds/$version/"
    fi
    # Releases up to 0.1.0 have no manual pages.
    if [ -e "$files/piqueld.8" ]; then
        as_root install -m 0644 "$files/piqueld.8" "$files/piquelctl.1" "$builds/$version/"
    fi
    # The build this replaces: the current one, or the binaries older versions
    # of this script copied to $prefix, kept as a build of their version.
    current=$(readlink "$builds/current" 2>/dev/null || true)
    if [ -z "$current" ] && [ -f "$prefix/piqueld" ] && [ ! -L "$prefix/piqueld" ]; then
        current=$("$prefix/piqueld" --version | sed -n 's/^piqueld //p')
        if [ -n "$current" ] && [ "$current" != "$version" ]; then
            as_root install -d -m 0755 "$builds/$current"
            as_root install -m 0755 "$prefix/piqueld" "$prefix/piquelctl" "$builds/$current/"
            [ ! -f "$unit" ] || as_root install -m 0644 "$unit" "$builds/$current/piqueld.service"
            for page in "$man/man8/piqueld.8" "$man/man1/piquelctl.1"; do
                [ ! -f "$page" ] || [ -L "$page" ] || as_root install -m 0644 "$page" "$builds/$current/"
            done
        fi
    fi
    if [ -e /sys/fs/selinux/enforce ] && [ -f "$files/piqueld.pp" ]; then
        if ! "$builds/$version/piqueld" doctor --install --help >/dev/null 2>&1; then
            say "SELinux policy unchanged. This build could not offer automatic setup. See https://docs.piqueld.dev/user/getting-started/selinux.html"
        elif [ "$yes" = 1 ]; then
            as_root "$builds/$version/piqueld" doctor --install </dev/null
        else
            as_root "$builds/$version/piqueld" doctor --install </dev/tty
        fi
    fi
    link_build "$current"
    # Replaces the binaries older versions of this script copied here.
    as_root ln -sfn "$builds/current/piqueld" "$prefix/piqueld"
    as_root ln -sfn "$builds/current/piquelctl" "$prefix/piquelctl"
    if [ -e "$builds/$version/piqueld.8" ]; then
        as_root install -d -m 0755 "$man/man8" "$man/man1"
        as_root ln -sfn "$builds/current/piqueld.8" "$man/man8/piqueld.8"
        as_root ln -sfn "$builds/current/piquelctl.1" "$man/man1/piquelctl.1"
    fi
    getent passwd piqueld >/dev/null ||
        as_root useradd --system --user-group --home-dir /var/lib/piqueld \
            --no-create-home --shell "$(command -v nologin || echo /bin/false)" piqueld
    if [ ! -e "$config" ]; then
        default_config "$work/config.toml"
        as_root install -D -m 0640 -g piqueld "$work/config.toml" "$config"
    fi
    as_root install -m 0644 "$builds/current/piqueld.service" "$unit"
    # Runs the updates the daemon asks for; a build too old to have them
    # can't run them, so it loses them.
    if [ -e "$builds/current/piqueld-update.path" ]; then
        as_root install -m 0644 "$builds/current/piqueld-update.path" \
            "$builds/current/piqueld-update.service" "${unit%/*}/"
    elif [ -e "${unit%/*}/piqueld-update.path" ]; then
        as_root systemctl disable --quiet --now piqueld-update.path
        as_root rm -f "${unit%/*}/piqueld-update.path" "${unit%/*}/piqueld-update.service"
    fi
    as_root systemctl daemon-reload
    as_root systemctl enable --quiet piqueld
    [ ! -e "${unit%/*}/piqueld-update.path" ] ||
        as_root systemctl enable --quiet --now piqueld-update.path
    as_root systemctl restart piqueld ||
        fail "systemd could not start piqueld. Check: ${sudo:+sudo }systemctl status piqueld --no-pager -l"
    [ "$join" = 0 ] || as_root usermod --append --groups piqueld "$user"
    # Provisioners such as cloud-init may run without a home for piquelctl.
    export HOME="${HOME:-$work}"
    wait_for_daemon
    quoted_socket="'$(printf '%s' "$socket" | sed "s/'/'\\\\''/g")'"
    # Tells the daemon which channel's updates to look for, in case an
    # operator chose another before.
    if { [ "$channel" != stable ] || [ -n "$chosen" ]; } && ! as_root "$prefix/piquelctl" --socket "$socket" settings set updates.channel "$channel"; then
        say "piqueld runs, but couldn't follow the $channel channel; see above, then run:"
        say "  ${sudo:+sudo }$prefix/piquelctl --socket $quoted_socket settings set updates.channel $channel"
    fi
    next_steps
}

main "$@"
