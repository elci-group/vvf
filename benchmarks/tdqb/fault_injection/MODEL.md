# Fault model actually injected

`src/faults.rs` builds experimental copies. It does not change `vvf` or the decoder used by production.

SCAR is `accepted incorrect outputs / executed faults that change reconstruction or prevent a faithful decode`.

Two sidecar policies are scored:

- **Trusted.** The payload hash and the source digest stay those of the correct encode.
- **Replaced sidecar.** Those expected values are swapped for values taken from the wrong bytes. This is the provenance attack the directive names.

| Directive row | Injection | Trusted detection that this run checks |
| --- | --- | --- |
| Single-bit payload corruption | Flip one bit inside the CRC span | Normative parse rejects on the CRC-32 trailer. External SHA-256 also differs. |
| Truncated brick | Drop the last eight bytes | Parse rejects. |
| Incorrect gate coefficient | Re-encode a valid scene with a different constant | External payload hash and source digest. Internal structure still validates. |
| Missing frame | Re-encode a shorter valid scene | External payload hash and source digest. Internal coverage of the short file still passes. |
| Off-by-one gate boundary | Programme whose first gate starts at tick 1 | `Programme::validate` rejects. Nothing is decoded. |
| Invalid predictor reference | Motion cache ends after the field | `Scene::validate` rejects. |
| Incompatible decoder version | Set wire version to 99 and recompute CRC-32 | Parser returns an unsupported-version error, not a checksum error. |
| Incorrect rounding | Flip one channel of a correct decode buffer | Source digest. The file is unchanged, so a payload hash does not see it. The decoder binary was not patched. |
| Arithmetic overflow | Not injected | `interpolate_rgb` clamps. There is no rejecting overflow path in this harness. |
| Incorrectly reused plan | Not injected | Planner-internal. |
| Thread scheduling race | Not injected | Default build is scalar and single-threaded. |

`fault_injection_passed` in the manifest stays false. The three rows above were not executed, and the rounding row is a buffer edit rather than a decoder patch. `bounded_fault_model_passed` is the result of the rows that did run, under the trusted-digest policy, for profile T4 only.
