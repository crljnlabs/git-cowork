# git-cowork-linux

A Linux version of [git-cowork](https://github.com/michael-smao/git-cowork), the
small, fast git client with a task board and code reviews that live inside
your repo. Work in progress.

The Mac app is included as a git submodule in `git-cowork/`. It is the
reference: tasks and reviews on `refs/cowork/main` must stay compatible with it.

```bash
git clone --recurse-submodules <this repo>
# or, in an existing clone:
git submodule update --init
```

## Install

There is no release yet. The `Packages` workflow builds x86_64 packages
for one: a `.deb` (Debian 12, Ubuntu 22.04 and newer), an `.rpm` (Fedora)
and an AppImage. They are built on Ubuntu 22.04 and need glibc 2.35 or
newer. On Arch, `packaging/aur/PKGBUILD` builds the newest commit.

`git cowork open [PATH]` starts the app; `git cowork` alone is a command line
tool for the same tasks and reviews (`git cowork list`, `git cowork inbox`).
The AppImage starts the app directly; `git-cowork-x86_64.AppImage cli list`
runs the command line tool.

## Build

```bash
cargo build --release
scripts/package.sh 0.1.0 dist deb       # or rpm, appimage
```

A local build needs the glibc of the machine it was built on. For packages
that run on older systems, use the `Packages` workflow: a tag `v*` builds
them and makes a release, and once the workflow is on the default branch it
can also be started from Actions.
