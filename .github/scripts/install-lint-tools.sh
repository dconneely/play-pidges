#!/bin/sh
#
# Installs CI's Lint tools into <bindir>: Linux x86-64 release binaries at
# pinned versions, checked against pinned SHA-256s. Versions are meant to
# match the locally installed tools the hooks run, but nothing checks it.
# Copied from the skills repository's script of the same name.
#
# usage: install-lint-tools.sh <bindir>

set -eu

bindir="${1:?usage: install-lint-tools.sh <bindir>}"
mkdir -p "$bindir"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

# fetch <url> <sha256> <the binary's path inside the archive>
# By relative name in $work, since a Windows-form path breaks sha256sum
# (a `\` prefix) and GNU tar ("host:file")
fetch() {
    name="${1##*/}"
    curl -fsSL -o "$work/$name" "$1"
    (cd "$work" && echo "$2  $name" | sha256sum -c - && tar -xf "$name" "$3")
    mv "$work/$3" "$bindir/"
}

# SHA-256 from Gitleaks' own checksums file for this release
fetch https://github.com/gitleaks/gitleaks/releases/download/v8.30.1/gitleaks_8.30.1_linux_x64.tar.gz \
    551f6fc83ea457d62a0d98237cbad105af8d557003051f41f3e7ca7b3f2470eb \
    gitleaks
