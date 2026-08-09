# sshs

Terminal user interface for SSH.

This repository is a fork of
[`quantumsheep/sshs`](https://github.com/quantumsheep/sshs), originally created
by Nathanael Demacon. Fork changes are maintained by Ramana Reddy. See
[FORK.md](FORK.md) for provenance and [LICENSE](LICENSE) for the retained MIT
license notice.

This fork is currently distributed from source. Package-manager entries and
version tables for the `sshs` name describe the upstream project, not the code
in this repository.

## Purpose

`sshs` provides a keyboard-driven view of hosts declared in OpenSSH client
configuration files. It is intended to make common tasks quick: search for a
host, connect through the system `ssh` client, add a concrete host, or update a
small set of frequently used connection settings.

It delegates authentication, key handling, network connections, and final
configuration interpretation to OpenSSH.

## Usage

Start with the default system and user configuration files:

```shell
sshs
```

Common alternatives:

```shell
# Read and update an explicit configuration file
sshs --config ~/.ssh/work-config

# Read several files; adding a host prompts for the destination file
sshs --config ~/.ssh/config ~/.ssh/work-config

# Start with a search and show proxy settings in the table
sshs --search production --show-proxy

# Display every CLI option and the interactive-key reference
sshs --help
```

When no `--config` path is supplied, new hosts are written to
`~/.ssh/config`. With an explicit path, that file is used for both discovery
and additions. Existing hosts are edited in their original `Host` declaration,
including declarations loaded through `Include`.

### Configuration files and order

Without `--config`, `sshs` attempts to read these files in the upstream order:

1. `/etc/ssh/ssh_config`
2. `~/.ssh/config`

Missing default files are skipped. The current working directory is not
searched automatically. To opt in to a project-local file, name it explicitly,
for example `sshs --config ./ssh_config`.

One or more explicit `--config` paths replace both defaults and are read in the
order supplied. This is discovery order, not a complete implementation of
OpenSSH option precedence; the files are parsed independently for the host
list. When connecting without `--config`, OpenSSH evaluates its normal defaults.
When `--config` is explicit, `sshs` invokes `ssh -F <source-file> <alias>` so the
file that supplied the selected host is used for that connection.

Write targets are intentionally narrower than read targets:

- without `--config`, new hosts are appended to `~/.ssh/config`;
- with one explicit path, new hosts are appended there;
- with multiple explicit paths, `sshs` prompts for the destination; and
- edits update the original `Host` declaration, including an included file.

### Interactive controls

| Key | Action |
| --- | --- |
| `↑` / `↓` | Move through hosts |
| `Enter` | Connect to the selected host |
| `a` | Add a host |
| `e` | Edit the selected host |
| `r` | Reload configuration files |
| `Esc` or `Ctrl+C` | Quit |

Typing filters the host list, except for the reserved `a`, `e`, and `r` action
keys. During editing, submit a blank value to keep the current setting or enter
`-` to remove it.

The editor supports `HostName`, `User`, `Port`, `ProxyJump`, and
`ProxyCommand`. Prefer `ProxyJump` for ordinary jump hosts. `ProxyCommand` is
available for advanced proxy services; OpenSSH executes that value through a
shell, so only enter commands you trust.

Command templates can replace the default `ssh <host>` invocation:

```shell
sshs --template 'ssh -v {{{name}}}'
```

Templates are tokenized and executed directly; shell operators such as pipes
and redirection are not interpreted unless the template explicitly invokes a
shell. Session start/end hooks are available through
`--on-session-start-template` and `--on-session-end-template`.

## Limitations

- `sshs` implements a useful subset of OpenSSH configuration evaluation. It
  does not reproduce every precedence, canonicalization, token-expansion, or
  `Match` rule; OpenSSH remains the authority for the effective configuration.
- Unknown directives are ignored when building the host list. They, comments,
  and unrelated lines are preserved when the editor updates a host block.
- The editor changes only `HostName`, `User`, `Port`, `ProxyJump`, and
  `ProxyCommand`. It does not rename aliases or create wildcard/negated `Host`
  pattern blocks.
- Editing a host loaded through `Include` requires write permission to the
  included source file. System-wide configuration files may require elevated
  privileges.
- `sshs` is not a credential manager and does not replace `ssh-agent`, key
  storage, host-key verification, or other OpenSSH security controls.
- The inline search reserves `a`, `e`, and `r` for actions, so searches
  containing those characters should be supplied with `--search` when starting
  the application.
- Validate complex configurations with OpenSSH itself, for example
  `ssh -G <host>`, before relying on changes in production.

## Backward compatibility

This fork is based on upstream `sshs` 4.7.2 and is versioned independently as a
pre-1.0 project. Existing OpenSSH configuration files require no migration, and
starting, searching, reloading, or connecting does not rewrite them. The
upstream default discovery order, existing CLI option names, multiple
`--config` values, templates, hooks, and the default `ssh <alias>` connection
remain supported. `--show-proxy-command` is retained; `--show-proxy` is an
additional alias.

Intentional behavior differences are:

- an explicit `--config` now controls the SSH connection through `ssh -F`; the
  upstream version used it only to populate the host list;
- `a`, `e`, and `r` are reserved for add, edit, and reload in the interactive
  view;
- include cycles and invalid edits fail with an error instead of continuing or
  partially rewriting a file; and
- corrected pattern and `Include` handling can change which hosts are displayed
  for configurations that the upstream parser interpreted incorrectly.

The compatibility commitment currently covers the CLI and OpenSSH config-file
workflow, not a Rust library API. Until the fork reaches 1.0, material behavior
changes will be called out here and in release notes.

## Requirements

- OpenSSH's `ssh` client must be installed and available on `PATH`.
- Building this fork requires a stable Rust toolchain with Cargo. Install it
  with [rustup](https://rustup.rs).

## Installation

No package-manager or prebuilt release currently represents this fork. Install
the current `master` branch directly with Cargo:

```shell
cargo install --locked --git https://github.com/ramana-git/sshs.git
```

Ensure Cargo's binary directory (normally `~/.cargo/bin`) is on `PATH`.

To inspect or modify the source before installing:

```bash
git clone https://github.com/ramana-git/sshs.git
cd sshs
cargo build --release --locked
# Or install it into ~/.cargo/bin:
cargo install --locked --path .
```

The compiled binary is `target/release/sshs` (`sshs.exe` on Windows).

## Troubleshooting

### [...]/.ssh/config: no such file or directory

Press `a` in the interface to add the first host; `sshs` creates the writable
config file and its parent directory when needed.

If you want to use another SSH config file, you can use the `--config` option.

Here's a sample `~/.ssh/config` file:

```nginx
Host *
  AddKeysToAgent yes
  UseKeychain yes
  IdentityFile ~/.ssh/id_rsa

Host "My server"
  HostName server1.example.com
  User root
  Port 22

Host "Go through Proxy"
  HostName server2.example.com
  User someone
  Port 22
  ProxyJump proxy.example.com

Host "Use a proxy service"
  HostName server3.example.com
  ProxyCommand connect-proxy %h %p
```

See the [OpenBSD `ssh_config` reference](https://man.openbsd.org/ssh_config.5)
for details on how to set up `~/.ssh/config`.

## License

This fork is distributed under the MIT License. The original upstream
copyright and permission notice are retained in [LICENSE](LICENSE), as required
when distributing copies or substantial portions of the software. Fork
provenance and the scope of local changes are documented in [FORK.md](FORK.md).
