# vvfa-convert: hosted lossless audio → `.vvfa`

`vvfa-convertd` is a small HTTP service. It takes lossless audio, encodes it with VVF's experimental audio codec, and returns a `.vvfa` only after decoding it again and checking every sample against the source. It serves its own drop-a-file page at `/`. It can also publish a Brave Creators verification file, so visitors using Brave Rewards can tip the site in BAT (Basic Attention Token). The converter itself is free and never asks for payment.

Like the codec crates, it uses the Rust standard library only. ffmpeg and ffprobe handle container decoding.

## Run it

```sh
cargo build --release --locked -p vvfa-convert
target/release/vvfa-convertd --listen 127.0.0.1:8080
# open http://127.0.0.1:8080/
```

Or with Docker, from the repository root:

```sh
docker build -f apps/vvfa-convert/Dockerfile -t vvfa-convert .
docker run --rm -p 8080:8080 vvfa-convert
```

The service speaks plain HTTP/1.1. Put it behind your platform's HTTPS or a TLS-terminating reverse proxy, and raise the proxy's request-body limit to match `--max-upload-mib`.

| Option | Default | Meaning |
| --- | --- | --- |
| `--listen ADDR` | `127.0.0.1:8080` | Bind address (`0.0.0.0:8080` in the image) |
| `--max-upload-mib N` | 512 | Largest accepted upload |
| `--max-minutes N` | 180 | Duration cap, counted as 8-channel 192 kHz samples |
| `--jobs N` | 2 | Conversions at once; others queue |
| `--queue-seconds N` | 60 | How long a queued upload waits before `503` |
| `--workers-per-job N` | 2 | Codec worker threads per conversion (output is identical at any count) |
| `--max-connections N` | 16 | Open connections, uploads included |
| `--tool-timeout-seconds N` | 600 | Wall-clock limit for each ffmpeg/ffprobe run |
| `--default-profile P` | `balanced` | `default`, `balanced` or `archival` |
| `--temp-dir DIR` | system temp | Where per-request work directories are made |
| `--ffmpeg PATH`, `--ffprobe PATH` | from `PATH` | Tool locations |
| `--brave-verification FILE` | off | Serve FILE at `/.well-known/brave-rewards-verification.txt` and show the BAT tip note |

## API

`POST /convert?profile=balanced&name=Track.flac` takes the file as the request body, with a `Content-Length` header. On success it returns `200` with the `.vvfa` as an attachment, plus these headers:

- `X-VVFA-Verified: exact`
- `X-VVFA-Frames`, `-Channels`, `-Rate`, `-Format`
- `X-VVFA-Source-Codec`, `-Source-Bits`, `-PCM-Bytes`
- `X-VVFA-Encode-Ms`, `-Verify-Ms`

```sh
curl --data-binary @Track.flac -o Track.vvfa "https://your.host/convert?profile=archival&name=Track.flac"
```

Failures return plain text with one of these statuses:

| Status | Meaning |
| --- | --- |
| `400` | Malformed file or request |
| `411` | No `Content-Length` |
| `413` | Too large |
| `415` | Not a lossless format, A-law/µ-law, or 64-bit samples |
| `503` | Busy |
| `500` | Tool, codec or verification failure |

`GET /healthz` returns `ok`.

## What it guarantees

- **Only lossless input.** The container is recognised by its magic bytes: WAV/RF64/BW64, FLAC, AIFF/AIFC, MP4/M4A (ALAC), WavPack, TTA, APE or TAK. ffprobe must then report a lossless codec. Lossy codecs are refused rather than "converted". WavPack's hybrid lossy mode cannot be told apart from a lossless file by probing, so a hybrid file without its correction file would be accepted as the audio it decodes to.
- **No file or network access through ffmpeg.** ffmpeg is forced to the recognised demuxer, with `-protocol_whitelist file`. An uploaded playlist, concat list or URL is refused at the sniffing step and never parsed.
- **Every bit kept.** The first audio stream is decoded to the narrowest raw PCM that holds every bit. A 24-bit stream carried in 32-bit words is narrowed to 24 bits only after ffmpeg hashes both forms equal. Samples are then widened exactly as `vvf-audio encode file.wav` widens them, so the output is byte-identical to the CLI's for the same PCM. On the 60 s test recording, WAV and FLAC uploads both matched `vvf-audio encode --profile balanced` byte for byte.
- **Verified before return.** The `.vvfa` is decoded and compared sample by sample with the source, frame count and header included. Any difference is a `500`, and no file is returned.
- **Nothing kept.** Each request works in its own directory, which is deleted when the request ends. The log records only status and duration. Tags, cover art and chapters are not carried into `.vvfa`.

## Brave Rewards (BAT tips)

1. Deploy the service on its public domain.
2. At Brave Creators, add the domain as a website channel and choose the verification file method. Brave gives you a file named `brave-rewards-verification.txt`.
3. Start the service with `--brave-verification /path/to/brave-rewards-verification.txt`. Brave fetches it from `https://your.domain/.well-known/brave-rewards-verification.txt`.
4. Once Brave verifies the channel, Brave users can tip the site in BAT from the Rewards panel. The page shows the tip note only while the file is configured.

Tips settle to the Brave Creators account. The service never handles wallets, keys or payments.

## Tests

```sh
cargo test -p vvfa-convert --release --locked --offline
```

The unit tests cover HTTP parsing, file-name sanitising, container sniffing, the codec allowlist, sample layouts and widening. The end-to-end tests start the real binary and upload the following, each of which must round-trip exactly:

- 16-bit WAV, FLAC and ALAC
- 24-bit WAV, FLAC and AIFF
- 8-bit WAV
- float WAV, including −0.0

They also check that it refuses the following:

- playlists and concat lists
- broken WAV and A-law
- oversized and chunked uploads
- path traversal
- unknown methods

The end-to-end tests skip when ffmpeg is not installed.
