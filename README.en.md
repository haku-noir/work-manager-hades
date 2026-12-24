# Work Manager Hades (WMH)

[日本語](README.md)

A command-line tool that keeps goals, questions, tasks, runs and decisions, together with how they came about. It can be used by people alone or together with AI agents, so that the current agreement and the reasons behind it can still be followed after people or methods change.

There are no packaged releases. Build it from source with `cargo build`; you need [rustup](https://rustup.rs/) and a C compiler. This makes `target/debug/wmh`.

The messages and the documents are written in Japanese. [README.md](README.md) walks through the first steps, from `wmh init` to the first backup. For the ideas behind it, see [docs/design.md](docs/design.md) and [docs/detail.md](docs/detail.md).

## License

Apache License 2.0. Copyright haku-noir.
