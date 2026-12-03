# VVF · Vectoral Video Format

VVF is an experimental video codec written in Rust. It describes how RGB pixels change over time: where a pixel stays still or follows a simple curve, the encoder can store the rule instead of every sample. Where a rule does not fit, it can store the original samples. The default is exact RGB8 reconstruction; bounded-error encoding is opt-in.

VVF is a research implementation, not a production codec. The repository includes memory-bounded tiled encoding, direct frame and region access, and a separate lossless audio experiment. Published measurements apply to the stated clips and settings, not to video in general.

## Try a lossless round trip

From the repository root on a Unix-like shell, with Rust and Cargo installed:

```sh
cargo build --release --locked --bin vvf
work="$(mktemp -d)"
vvf="$PWD/target/release/vvf"

"$vvf" generate flash -o "$work/source.rgbv"
"$vvf" encode "$work/source.rgbv" -o "$work/video.vvf"
"$vvf" verify "$work/video.vvf" --source "$work/source.rgbv"
"$vvf" decode "$work/video.vvf" -o "$work/decoded.rgbv"
cmp "$work/source.rgbv" "$work/decoded.rgbv"
```

The example uses the CLI's RGBV fixture interchange format, not MP4 or Y4M. The encoder does not overwrite existing outputs.

## Explore the docs

| If you want to… | Start here |
| --- | --- |
| Understand the format or use the CLI | [Codec and CLI guide](docs/codec-guide.md) |
| Build against the format | [Wire specifications and documentation index](docs/index.md) |
| Reproduce measurements or check the limitations | [Benchmarks and evidence](docs/benchmark.md) |
| Encode audio or experiment with LAN workers | [Lossless audio](docs/audio.md) · [Networking](docs/networking.md) |

The rendered documentation is built by the [Docs workflow](https://github.com/elci-group/vvf/actions/workflows/docs.yml). To build or serve it yourself, see [Building the documentation](docs/building-docs.md).

## Contributing

For a change to the codec, keep exact reconstruction (or the requested error bound) testable and state the input, settings and hardware behind any performance claim. See the [acceptance checks](docs/codec-guide.md#acceptance). This reference implementation is [MIT licensed](LICENSE).
