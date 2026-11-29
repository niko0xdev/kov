# Contributing to Kov

Start with the [getting started guide](docs/getting-started.md) to run a local task. The [architecture guide](docs/architecture/README.md) explains contracts, verification, and persistence.

## Report an issue

Search [existing issues](https://github.com/niko0xdev/kov100x/issues) before opening one. For a bug, include the Kov version, operating system, host CLI if used, steps to reproduce the issue, and expected and actual results. A small, sanitised example is useful when a contract or Git workspace is involved.

Use the [security policy](SECURITY.md) for vulnerability reports. Keep credentials, signed approvals, and private project data out of public issues, test fixtures, and pull requests.

## Make a change

Install Git, rustup, and the build tools required by Rust. The checkout specifies the Rust toolchain in [`rust-toolchain.toml`](rust-toolchain.toml). The end-to-end test also uses Go 1.22 or newer.

```sh
cargo build --locked
cargo test --locked
```

Use `cargo run --locked -- --help` to run your local CLI. Run the relevant integration test when you change behaviour, and update the user guide or schemas when you change a documented interface.

Open a pull request against `main`. Describe the user-visible change, the verification you ran, and any compatibility implications. Keep related changes together and follow the [code of conduct](CODE_OF_CONDUCT.md) in project discussions.

Kov uses the [Apache License 2.0](LICENSE). Maintainers use the [release guide](docs/releasing.md) for packaging and release checks.
