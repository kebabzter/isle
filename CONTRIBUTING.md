# Contributing

Pull requests are welcome, and so are forks if I am too slow.

- **Bug:** open an issue with what `isle --version` and `hyprctl version` say, what you did, and what `isle` prints when you start it in a terminal. If it crashed, add `~/.local/state/isle/crashes`, which only says when and where.
- **Small fix:** open a pull request.
- **Tab:** add yours to `contrib/tabs`.
- **New feature:** open an issue first. isle should stay minimal, so I may say no.

Before a pull request:

```sh
cargo fmt
cargo clippy --all-targets -- -D warnings
cargo test
ISLE_WRITE=1 cargo test manual            # after a change to contrib/config.toml
cargo run -- render all --out /tmp/isle   # draws every view to a PNG
```

`src/sources` collects what happens, `src/state.rs` holds it, `src/views` draws it, `src/shell.rs` handles windows and input, and `src/lock` is the lock screen.
