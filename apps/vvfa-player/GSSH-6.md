# GSSH/6 consumer envelope — VVFA Audio

This project adopts the **Candidate GSSH/6 compliance envelope** defined by
`/home/sal/goya/docs/gssh/GSSH-6.md`. GSSH/6 introduces no new scene grammar.
The player and its headless checker are intentionally **pinned** to the
`static-player/1` semantic subset of shared GSSH/4-live admission. The pin is
chosen because application behavior is supplied by the native host, rather
than implementing arbitrary D1/D2 scene programs. It is tested and fail-closed.
This is not a claim that the entire Goya project, its other consumers, GSSH/5
capability resolution or GSSH/6 itself has been ratified or fully qualified.

## Consumers and shared provider

`gssh-consumers.toml` registers every maintained entry point in this player:
the native UI and `--check`. Both call the same `admission::admit` boundary,
which uses `goya_lang::handoff::admit_v4_live`. The immutable handoff, exact
source digest, source entries and stable authored origins remain attached to
each scene throughout layout/runtime. No compatibility parser is used.

The external shared provider is Goya's `goya-lang`, maintained and registered
in its own checkout. Its canonical `strict_corpus` suite is run directly, not
copied or relabelled as a player test. The local register is validated by
Goya's canonical `scripts/gssh_compliance.py`, configured with this VVF root,
this register and an apps/ source-root scan. `--require-complete` rejects
partial/blocked consumer dispositions. The provider's own project-wide register
is outside this player's scope and is not promoted to complete by this report.

## Semantic preservation and exact refusal

| Construct | Consumer behavior |
| --- | --- |
| `id` | Preserved in immutable shared origins; required names/IDs agree with explicit host bindings; duplicate/renamed host binding names are refused. |
| `position_p`, `extent_p` | Shared proportional 2D layout at current window size; nonzero Z is refused. |
| `fill`, `text`, `text-size-p` | Used by the native styled renderer. Documented host-bound labels, progress/volume geometry, selection and notice colors are derived from application state. |
| `@button` | Only named, authored host-bound controls are admitted; changing a bound button to a cell is refused. All remaining visual cells have no implied action. |
| `@input` / `@iden` | Only path/filter inputs are admitted. Labels/hints remain in the handoff and are shown as focus-help cards; Tab focuses the inputs. Native AT-SPI qualification is not claimed. Identity metadata on other element types is refused. |
| Notification cards | Three authored card-slot IDs with host-owned content, expiry and dismissal; notification scenes pass the same profile and subset gate. |
| Arbitrary state/interactions/effects, persistence, platform rules, gestures, spatial content | Refused before rendering. In particular, a valid shared live-state fixture is rejected rather than losing its meaning. GSSH/5 negotiation is not performed or claimed. |
| Stroke, anchors, wrap, scroll, live text bindings and other renderer properties | Refused, rather than accepted and discarded. Some valid shared profiles accept these; this narrower pin does not. |
| Absolute lengths, unknown syntax/properties, draft constructs | Shared strict admission emits its original `GY-E…` code and UTF-8 source span. |

Consumer diagnostics are distinct from shared diagnostic codes:

| Code | Source range |
| --- | --- |
| `VVFA-GSSH6-E001` | Canonical declaration entry. Platform rules point to the exact feature rule; persistence/state point to their shared declaration range. |
| `VVFA-GSSH6-E002` | Exact unsupported property; identity on an unsupported target points to its owning element. |
| `VVFA-GSSH6-E003` | Element whose authored ID/name binding changed or became ambiguous. |
| `VVFA-GSSH6-E004` | Interactive element with no implemented binding or wrong element kind. |
| `VVFA-GSSH6-E005` | Exact proportional geometry property with nonzero Z. |
| `VVFA-GSSH6-E006` | Ontology range containing a missing required host control. |
| `VVFA-GSSH6-E007` | Oversize source range; scene input reads stop after 1MiB plus one sentinel byte. |

Tests include UTF-8 text preceding refusals, exact ranges, shared strict error
preservation, source digest/origin retention, identity/kind drift, nonzero Z,
missing controls, unsupported properties and declarations. Positive tests use
both actual scene files. The canonical oracle separately checks accepted and
rejected shared fixtures, deterministic token/byte mutations and stable origins.

## Four independent evidence dimensions

`check_gssh6.py` runs the canonical inventory validator and both conformance
suites, runs warning-free player lint, admits/decodes through the built
`--check` consumer and emits a source/artifact-hashed report. Its local pin gate
does not equate parser acceptance with native platform qualification.

1. **Strict source admission:** shared GSSH/4-live oracle and authored scenes.
2. **Semantic preservation or refusal:** consumer pin matrix and negative
   source-span tests; unsupported semantics never reach target output.
3. **Runtime behavior:** player tests and full native VVFA decode, plus
   separately recorded muted PipeWire tests with stream error counters.
4. **Named platform qualification:** Linux x86_64, COSMIC Wayland/PipeWire is
   the observed host. Audio-device delivery and native window creation are
   bounded observations. Automated external click testing was unavailable
   because the desktop automation bridge required `DISPLAY` in this Wayland
   session. Arbitrary device, compositor, native accessibility, Windows,
   browser, mobile and surround-output qualification remain unverified.

The report must retain these distinctions. Passing registration or headless
tests alone is not reported as total Goya compliance or universal platform
qualification. Editing scenes into an unsupported construct gives a refusal
before a window, output file or audio device is created.

## Reproduce the local gate

```sh
python3 apps/vvfa-player/check_gssh6.py
deliver --spec apps/vvfa-player/deliver.toml --base . --allow-commands --strict
```

The checker uses installed local Goya paths explicitly and never changes that
checkout. Evidence is retained under `artifacts/vvfa-player-20261205/`, with
commands, source hashes, binary digest and separate qualification limitations.
