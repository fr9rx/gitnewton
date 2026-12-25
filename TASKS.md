# Tasks

## In progress

- gitnewton v1: [spec](specs/gitnewton-v1.md)
  - [x] Step 0: glass test, with our pinned GPUI and glass renderer:
        [report](docs/step-0-glass-test.md). The owner approved the looks, with flat, thinner
        branches and commits
  - [ ] Step 1: local Git and the branch tree. Built, tested and measured:
        [report](docs/step-1-local-git.md). Waiting for the owner to try it
  - [ ] Step 2: pull requests, in a tab that is always there. Built and tested:
        [report](docs/step-2-pull-requests.md). Waiting for the owner to try it
  - [ ] Step 3: issues and notifications
  - [ ] Step 4: CI
- Newton motion: [spec](specs/newton-motion.md)
  - [ ] Part 1: Newton's cradle, springy branches and the click. Built, tested and measured:
        [report](docs/newton-motion.md). Waiting for the owner to try it
  - [ ] Part 2: falling apple, and throwing the tree
- [x] Installer for one Windows user: `scripts/build-installer.ps1` makes
      `target/gitnewton-setup.exe`. Not signed, so Windows may warn about it on another PC.
      A version tag such as `v6.0.2` builds and checks it on GitHub, then publishes it as a release

## Later

- TUI on the same core
