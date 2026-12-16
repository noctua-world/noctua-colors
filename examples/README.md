# Examples

Two consumers, proving the export path end to end. Both are **outside the
workspace**: a sibling project is not a member of this one, and an example that
built only because the workspace resolved something for it would prove nothing.

## `consumer-rust`

One path dependency on `system/rust`, then `use`. No build script, no macro, no
runtime — every color is a `const`.

```bash
cargo run --manifest-path examples/consumer-rust/Cargo.toml --target-dir "${CARGO_TARGET_DIR:-target}/examples"
```

From the repository root, into `examples/` in the target directory, `target/` or wherever
`CARGO_TARGET_DIR` puts it, which is where `cargo xtask check` builds it. Where a cargo
configuration's `build.target-dir` moves the target directory instead, write that directory in
place of `target`. A `cargo run` inside `examples/consumer-rust` would start a build directory of
its own there, which nothing sweeps.

It is run by `cargo xtask check`, not merely compiled: it asserts the neutral
ramp is monotone in lightness, so running it tests the generated output rather
than only the manifest.

## `consumer-web`

Three `<link>` tags — `system/css/ramp.css`, `contexts.css` and the default theme,
which is the whole integration and the reason all three are needed: a theme file
alone defines no `--nc-gray-*` and no `--nc-color-*`, and CSS drops an undefined
custom property without saying so. Open `index.html` in a browser — there is
nothing to install and nothing to build.

```bash
xdg-open examples/consumer-web/index.html
```

It defines no colors of its own. Every value in it is a token, which is why the
mode toggle restyles the whole page and why the `references` gate can verify
that each of the 24 tokens it names is one the compiler actually ships.

Both are checked by `cargo xtask check`. If a rename in an emitter breaks a
consumer, it breaks here — in this repository, on the next run — rather than in
a sibling project three weeks later.
