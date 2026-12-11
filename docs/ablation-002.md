# Dictionary, motion and SS-1 feature ablation

> **In short:** Each storage feature (dictionaries, motion, SS-1 row sharing) is turned on and off over tiny synthetic clips, and the bytes are recorded, losses included. The clips are 16×12 pixels × 32 frames, so this shows what each mechanism can do, not how it performs on real video.

This is a synthetic lossless experiment, not production qualification or a
comparison against a conventional video codec. The initially empty retained
report was regenerated on 2026-11-27 with the maintained release CLI:

```sh
python3 tools/ablation.py --vvf target/release/vvf --output /tmp/vvf-subspacing-final-ablation --repetitions 1
```

[Complete report](evidence/ablation-002.json) retains commands, hashes,
container bytes, exact reconstruction checks, repeated encoding determinism,
and a single timing observation per configuration. One observation provides
no confidence interval. These are tiny 16x12, 32-frame synthetic fixtures;
results do not establish real-world video performance or energy savings.

A disables dictionaries, motion and subspacing. B enables only dictionaries.
C enables dictionaries and motion. Motion-only enables motion without either
storage experiment. D enables dictionaries, motion and row-scoped SS-1.

| Fixture | A bytes | B bytes | C bytes | D bytes | SS-1 saving vs C |
| --- | ---: | ---: | ---: | ---: | ---: |
| static | 3108 | 3108 | 3108 | 2852 | 256 |
| gradient | 3684 | 3507 | 3507 | 3507 | 0 |
| flash | 4452 | 4452 | 4452 | 4288 | 164 |
| cut | 5412 | 5412 | 4028 | 3764 | 264 |
| noise | 22308 | 22308 | 22308 | 22308 | 0 |
| repeat | 16644 | 3700 | 3700 | 3700 | 0 |
| moving | 5628 | 5628 | 3432 | 3168 | 264 |
| overlap | 7572 | 7572 | 7572 | 7408 | 164 |

D saves bytes in five fixtures and retains the previous size in three.
The static reduction is 8.24%; moving is 7.69%. The exact SS-1 same-scene
comparison and error-bound-three checks are separately retained in
[subspacing tests](evidence/subspacing-tests.txt). This measures complete
files, including row descriptors, dictionaries, motion resources and CRC.

D has no decoder evaluation-sharing advantage: its scalars expand into RGB
gates during parsing. Unsupported rows retain RGB, and a whole candidate
is rejected when its complete file is not smaller. The compiler's automatic
motion detector remains restricted to one exact reusable sprite; overlap
still uses its independent underlying field when tracking is unsupported.

[Wire specification](../specs/reference-v3.md) defines integer arithmetic,
row scope, fallback and limitations. The earlier
[conventional-codec benchmark](benchmark.md) remains a separate historical
experiment; its AV1 results have not been rerun with this extension.
