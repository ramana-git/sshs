# sshs

<a href="https://repology.org/project/sshs/versions">
    <img src="https://repology.org/badge/vertical-allrepos/sshs.svg" alt="Packaging status" align="right">
</a>

Terminal user interface for SSH.

This repository is a fork of
[`quantumsheep/sshs`](https://github.com/quantumsheep/sshs), originally created
by Nathanael Demacon. Fork changes are maintained by Ramana Reddy. See
[FORK.md](FORK.md) for provenance and [LICENSE](LICENSE) for the retained MIT
license notice.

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

<br>
<br>

[![example](https://i.imgur.com/vdve7d5.gif)](https://asciinema.org/a/642202)

## Requirements

You need to have `ssh` installed and accessible from your terminal.

## Installation

The package-manager commands and upstream release link below install the
official upstream project. They do not necessarily include this fork's
changes.

### Homebrew

```shell
brew install sshs
```

### Chocolatey

Thanks to [Jakub Levý](https://github.com/jakublevy/chocopkgs/tree/master/sshs) for maintaining this package on Chocolatey.

```shell
choco install sshs
```

### Arch Linux

```shell
pacman -S sshs
```

### Alpine Linux

`sshs` is available in Alpine Linux [testing repository](https://pkgs.alpinelinux.org/package/edge/testing/x86_64/sshs).

```shell
apk add sshs
```

### NetBSD

`sshs` is available on NetBSD from the [official repository](https://pkgsrc.se/security/sshs).

```shell
pkgin install sshs
```

### NixOS / Nix

#### As a Flake

```shell
nix profile install 'github:quantumsheep/sshs'
```

#### In your NixOS configuration

```nix
environment.systemPackages = with pkgs; [ sshs ];
```

#### In your Home Manager configuration

```nix
home.packages = with pkgs; [ sshs ];
```

### From upstream releases

The upstream project publishes prebuilt binaries for Linux, macOS, and Windows
at <https://github.com/quantumsheep/sshs/releases>.

### Build this fork from source

Building sshs from sources requires [Rust](https://www.rust-lang.org/) compiler and [Cargo](https://doc.rust-lang.org/cargo/) to be installed. You can install them with [rustup](https://rustup.rs).

Be sure to have `~/.cargo/bin` in your `PATH` environment variable.

Clone this fork, then build or install it locally:

```bash
git clone https://github.com/ramana-git/sshs.git
cd sshs
cargo build --release
# Or install it into ~/.cargo/bin:
cargo install --path .
```

The binary will be located at `./target/release/sshs` once the build is complete.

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

You can check the [OpenBSD `ssh_config` reference](https://man.openbsd.org/ssh_config.5) for more information on how to setup `~/.ssh/config`.

## License

This fork is distributed under the MIT License. The original upstream
copyright and permission notice are retained in [LICENSE](LICENSE), as required
when distributing copies or substantial portions of the software. Fork
provenance and the scope of local changes are documented in [FORK.md](FORK.md).
