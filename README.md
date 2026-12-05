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
