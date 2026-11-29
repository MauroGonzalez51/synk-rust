# synk

Keep directory replicas in sync, but only once the source has gone quiet.

`synk` mirrors a directory (for example a [Borg](https://www.borgbackup.org/) repository) into one or more replicas on other disks. A background daemon watches the source and waits until **nothing under it has changed for a whole quiet period** (60 s minimum, configurable per pair). Only then does it run `rsync`. That keeps the replica from fighting a running backup for disk I/O, and it never copies a half-written repository.

## How it works

1. The daemon watches every configured source directory with inotify.
2. Each change restarts that pair's quiet-period timer.
3. When the timer expires, `synk` compares a cheap manifest hash (path, size, mtime of every file, no contents read) of both sides.
4. It runs `rsync -a --delete` in the right direction, or does nothing if the sides already match.
5. The outcome is recorded and shown by `synk daemon status`.

### Directions

| Direction | Behavior |
| --- | --- |
| `single` (default) | `from` is the source of truth. `to` becomes an exact copy of it, **including deleting files that only exist in `to`**. |
| `both` | Changes flow either way, but only if just one side changed since the last sync. If both sides changed, `synk` aborts and reports it. It never merges. |

> `both` is risky for Borg repositories: two diverging copies of a repository can corrupt it. Prefer `single`.

### Safety rules

- **Empty source is refused.** An unmounted disk looks like an empty directory, and `rsync --delete` would wipe the replica. `synk` refuses to sync from an empty source into a non-empty destination.
- **Divergence aborts.** In `both` mode, changes on both sides since the last sync are reported, never overwritten.
- **One daemon at a time.** The daemon holds a lock on `daemon.lock`. A second `synk daemon` exits with `daemon already running (pid N)`. The kernel drops the lock when the process dies, so it never goes stale.
- **Interrupted syncs resume.** While rsync runs, its pid and direction are recorded in `running.json`. If the daemon stops mid-sync (restart, reboot, kill), the next start finishes that same direction. If that rsync is somehow still alive, the pair waits instead of starting a second one.
- **Progress needs rsync 3.1+.** `synk` reads rsync's own `--info=progress2` output to show a percentage and an ETA. With an older rsync, or if the output is not understood, syncing works the same and the status simply shows no progress.
- **Errors retry.** A failed, raced or aborted sync is retried after another quiet period. Nothing is retried in a tight loop.
- **The daemon never creates a destination.** Only `synk path add` does, and it warns when it does, because a missing destination usually means an unmounted disk.

## Requirements

- Linux with systemd (the daemon runs as a user service)
- [`rsync`](https://rsync.samba.org/) on `PATH` (3.1 or newer to see progress and ETA; any version syncs)
- Rust 1.89 or newer to build (edition 2024)

## Install

```sh
git clone <this repository> synk
cd synk
cargo build --release
mkdir -p ~/.local/bin
ln -sf "$PWD/target/release/synk" ~/.local/bin/synk
```

Make sure `~/.local/bin` is on your `PATH`, then check it:

```sh
synk --version
```

### Run it as a service

`synk` prints its own systemd user unit. Point `--exec` at the path you installed, preferably the symlink so rebuilding keeps working:

```sh
mkdir -p ~/.config/systemd/user
synk daemon unit --exec ~/.local/bin/synk > ~/.config/systemd/user/synk.service
systemctl --user daemon-reload
systemctl --user enable --now synk
```

Without `--exec`, the unit points at the running executable with symlinks resolved, which breaks if you later move the repository or run `cargo clean`.

After rebuilding, restart the service:

```sh
cargo build --release
synk daemon restart      # same as: systemctl --user restart synk
```

### Shell completions

```sh
synk complete --shell fish          # installs into ~/.config/fish/completions
synk complete --shell bash --print > ~/.local/share/bash-completion/completions/synk
synk complete --shell zsh  --print > ~/.zfunc/_synk
```

Without `--print`, bash and zsh completions are written to system directories and need root. Printing lets you put them anywhere. Omit `--shell` to detect your shell.

## Usage

### Pairs

```sh
# Mirror a directory into a replica (creates the destination if missing)
synk path add ~/backups/borg /mnt/disk2/borg

# Choose the direction and the quiet period (milliseconds, minimum 60000)
synk path add ~/docs /mnt/disk2/docs --direction both --delay 120000

# Several replicas of one source are fine
synk path add ~/backups/borg /mnt/disk3/borg

synk path list                       # what is configured
synk path remove ~/backups/borg /mnt/disk3/borg
```

Paths must be absolute or start with `~`. Relative paths are rejected, because the daemon does not share your working directory. The config keeps paths as you typed them. At runtime they are expanded to absolute paths with symlinks resolved, and a pair whose paths overlap (equal or nested) is rejected.

The daemon picks up changes to the config on its own. No restart needed.

### Daemon

```sh
synk daemon status                   # service state, sync in progress, last outcome per pair
synk daemon status --watch           # keep refreshing (-w), every 2 s
synk daemon status -w --interval 5   # every 5 s
synk daemon restart
synk daemon unit --exec <path>       # print the systemd unit
synk daemon                          # run in the foreground (what systemd runs)
```

Example status output:

```
service: active (enabled)
syncing now: /home/me/backups/borg -> /mnt/disk2/borg (push, 61%, 55.0 MB/s, ETA 6 min 12 s, rsync pid 4242, started 40 s ago)
/home/me/backups/borg -> /mnt/disk2/borg   single  pending
/home/me/photos       -> /mnt/disk2/photos single  synced, 4 min ago (copy took 22 min)
/home/me/docs         -> /mnt/disk2/docs   both    RETRYING, 2 min ago: both sides changed since last sync, aborting (last copy 3 h ago)
```

Each pair shows one of:

| State | Meaning |
| --- | --- |
| `pending` | The daemon has not tried this pair yet. |
| `synced, <age> (copy took <time>)` | The last attempt copied data and finished `<age>` ago. |
| `up to date, checked <age>, last copy <age> (took <time>)` | The last attempt found nothing to copy. The last time data really moved is kept apart from the last check. |
| `RETRYING, <age>: <reason>` | The last attempt failed and will be retried after another quiet period. |
| `invalid: <reason>` | The pair in the config is not valid (relative path, delay under 60 s, overlapping paths). |

Restarting the daemon re-checks every pair once, which is why a pair can be `up to date, checked 2 min ago` long after its last copy. Logs go to the journal:

```sh
journalctl --user -u synk -f
```

## Files

Paths follow the XDG base directories.

| File | Purpose |
| --- | --- |
| `~/.config/synk.d/config.json` | The configured pairs. Edit with `synk path ...` or by hand. |
| `~/.local/state/synk/state.json` | Hash of each `both` pair at its last sync, used to tell which side changed. |
| `~/.local/state/synk/status.json` | Last outcome of each pair and when data last moved, read by `synk daemon status`. |
| `~/.local/state/synk/running.json` | The rsync in progress (pair, direction, pid, latest progress). Used to resume after a stop. |
| `~/.local/state/synk/daemon.lock` | Held by the running daemon. Holds its pid. |
| `~/.config/systemd/user/synk.service` | The user unit from `synk daemon unit`. |

`config.json` looks like this:

```json
{
  "paths": [
    {
      "from": "~/backups/borg",
      "to": "/mnt/disk2/borg",
      "direction": "single",
      "delay": 60000
    }
  ]
}
```

## Development

```sh
cargo test      # needs rsync; some tests start real rsync and inotify watchers
cargo clippy --all-targets
cargo fmt
```

Source layout:

```
src/
  main.rs            entry point
  cli/               command line (clap): path, daemon (restart, status, unit)
  config/            config file model, path expansion and validation
  daemon/            the daemon
    schedule.rs        per-pair quiet-period timers (pure, no clock or disk)
    watch.rs           inotify wrapper
    lock.rs            single-instance lock
  mirror/            deciding what to copy and running rsync
  manifest.rs        directory hash (path, size, mtime)
  status/            per-pair outcome shown by `daemon status`
  running.rs         record of the rsync in progress
  state.rs           per-pair baseline hashes
  store.rs           atomic JSON file helper
```

Commits follow [Conventional Commits](https://www.conventionalcommits.org/).

## License

[MIT](LICENSE)
