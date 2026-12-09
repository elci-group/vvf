# Decode Qualification Manifest

`dqm.toml` is written by `cargo run -p vvf-tdqb --release --bin tdqb`.

`qualification_status` stays `pending`. The fixed-resolution corpus, the cross-platform matrix, and the unexecuted fault rows are not done. Do not remove `verify_brick` or the independent whole-file compare on the strength of this manifest.

`total_trials` counts smoke clips, not channel samples. Neighbouring samples share gates and share this binary, so they are not independent Bernoulli trials.
