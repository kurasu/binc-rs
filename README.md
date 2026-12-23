# binc-rs

Rust implementation of the [binc file format](https://github.com/kurasu/binc).

This is a work in progress. Its a bit wilder than the Java version, as I'm trying out different things.
It includes various a operations that are not part of the version 1 specification, and a toy network protocol of
transferring operations. I will probably separate out a clean version of the version 1 specification soon.

Apart from the library itself, it includes a server, and a command-line tool to browse and edit documents in the terminal, live with
others:

![Browsing a server, editing with somebody else, losing the connection, and going back in time](docs/binc.gif)

```bash
cargo run --release -p binc-cli -- binc://localhost
```

The [plan](docs/cli.md) for it has the details, and the [roadmap](docs/roadmap.md) the rest.

There are also couple of gui apps (using egui) to try out things including binc explorer which is supposed to become
a generic viewer editor-thing.
