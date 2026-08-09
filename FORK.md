# Fork provenance

This repository is a fork of
[`quantumsheep/sshs`](https://github.com/quantumsheep/sshs), originally created
by Nathanael Demacon.

- Upstream project: <https://github.com/quantumsheep/sshs>
- Upstream license: MIT
- Original copyright: Copyright (c) 2022 Nathanael Demacon
- Fork maintainer: Ramana Reddy

The fork changes are based on upstream commit
[`714c8cb`](https://github.com/quantumsheep/sshs/commit/714c8cbd38baa46a3c990ad889c9b9568a6bc0c8)
(`fix: give an actionable error when the SSH config file is missing`, dated
2026-07-09). The repository retains the upstream Git history from that point.

## License preservation

The upstream MIT license text and copyright notice are retained unchanged in
[`LICENSE`](LICENSE). The fork's modifications are distributed under the same
MIT license.

## Material fork changes

The fork currently includes:

- safer SSH configuration parsing and command execution behavior;
- interactive host addition, editing, and configuration reload;
- correct writes to default, explicit, and included configuration files;
- `ProxyJump` and `ProxyCommand` editing support;
- expanded validation, tests, documentation, and CLI help.

This provenance file is informational. The controlling license terms are in
[`LICENSE`](LICENSE).

## Third-party dependencies

Cargo dependencies are not relicensed by this repository. Each dependency
remains subject to its own license terms. Anyone distributing compiled binaries
should generate and review a third-party license bundle for the exact target and
locked dependency set used for that release.
