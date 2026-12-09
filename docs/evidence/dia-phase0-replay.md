## docs/evidence/dia-phase0-crop4k.tsv: 16 bricks, samples wins 6, inexact 0
  k=2: proxy winner = full winner 14/16 (misses: says samples 1, says planner 1); proxy cost 31.5% of full
  k=4: proxy winner = full winner 10/16 (misses: says samples 4, says planner 2); proxy cost 12.5% of full
  k=8: proxy winner = full winner 11/16 (misses: says samples 1, says planner 4); proxy cost 3.8% of full
| policy | retention | avoided | time | bytes | identical |
|---|---|---|---|---|---|
| all (today) | 16/16 | 0% | +0.0% | +0.000% | 16/16 |
| oracle | 16/16 | 50% | -46.3% | +0.000% | 16/16 |
| always planner | 10/16 | 50% | -52.1% | +1.059% | 10/16 |
| always samples | 6/16 | 50% | -47.9% | +1.919% | 6/16 |
| ds k=2 | 14/16 | 50% | -15.7% | +0.330% | 14/16 |
| ds k=2 margin>5% | 16/16 | 19% | +16.3% | +0.000% | 16/16 |
| ds k=2 margin>10% | 16/16 | 9% | +25.1% | +0.000% | 16/16 |
| ds k=2 margin>20% | 16/16 | 3% | +28.8% | +0.000% | 16/16 |
| ds k=2 margin>40% | 16/16 | 3% | +28.8% | +0.000% | 16/16 |
| ds k=2 ratio LOO | 12/16 | 50% | -17.0% | +0.424% | 12/16 |
| stat k=2 mad_t LOO | 10/16 | 50% | -47.1% | +1.388% | 10/16 |
| ds k=4 | 10/16 | 50% | -36.2% | +0.981% | 10/16 |
| ds k=4 margin>5% | 16/16 | 12% | +2.7% | +0.000% | 16/16 |
| ds k=4 margin>10% | 16/16 | 6% | +8.6% | +0.000% | 16/16 |
| ds k=4 margin>20% | 16/16 | 3% | +9.7% | +0.000% | 16/16 |
| ds k=4 margin>40% | 16/16 | 0% | +12.5% | +0.000% | 16/16 |
| ds k=4 ratio LOO | 10/16 | 50% | -36.9% | +1.137% | 10/16 |
| stat k=4 mad_t LOO | 10/16 | 50% | -47.2% | +1.388% | 10/16 |
| ds k=8 | 11/16 | 50% | -44.8% | +0.866% | 11/16 |
| ds k=8 margin>5% | 15/16 | 12% | -7.2% | +0.173% | 15/16 |
| ds k=8 margin>10% | 16/16 | 3% | +1.0% | +0.000% | 16/16 |
| ds k=8 margin>20% | 16/16 | 3% | +1.0% | +0.000% | 16/16 |
| ds k=8 margin>40% | 16/16 | 0% | +3.8% | +0.000% | 16/16 |
| ds k=8 ratio LOO | 10/16 | 50% | -44.8% | +1.184% | 10/16 |
| stat k=8 mad_t LOO | 10/16 | 50% | -47.3% | +1.388% | 10/16 |
| prev margin>2% (MADP P1) | 16/16 | 16% | -12.3% | +0.000% | 16/16 |
| prev>2% and ds k=4 agree | 16/16 | 3% | +10.5% | +0.000% | 16/16 |
| prev>2% and ds k=8 agree | 16/16 | 6% | -2.5% | +0.000% | 16/16 |

## docs/evidence/dia-phase0-c512.tsv: 24 bricks, samples wins 2, inexact 0
  k=2: proxy winner = full winner 20/24 (misses: says samples 3, says planner 1); proxy cost 32.2% of full
  k=4: proxy winner = full winner 16/24 (misses: says samples 7, says planner 1); proxy cost 12.5% of full
  k=8: proxy winner = full winner 16/24 (misses: says samples 6, says planner 2); proxy cost 3.9% of full
| policy | retention | avoided | time | bytes | identical |
|---|---|---|---|---|---|
| all (today) | 24/24 | 0% | +0.0% | +0.000% | 24/24 |
| oracle | 24/24 | 50% | -51.4% | +0.000% | 24/24 |
| always planner | 22/24 | 50% | -51.5% | +0.132% | 22/24 |
| always samples | 2/24 | 50% | -48.5% | +6.440% | 2/24 |
| ds k=2 | 20/24 | 50% | -18.2% | +0.301% | 20/24 |
| ds k=2 margin>5% | 24/24 | 29% | +6.1% | +0.000% | 24/24 |
| ds k=2 margin>10% | 24/24 | 17% | +16.6% | +0.000% | 24/24 |
| ds k=2 margin>20% | 24/24 | 6% | +26.4% | +0.000% | 24/24 |
| ds k=2 margin>40% | 24/24 | 4% | +27.8% | +0.000% | 24/24 |
| ds k=2 ratio LOO | 20/24 | 50% | -19.5% | +0.285% | 20/24 |
| stat k=2 mad_t LOO | 21/24 | 50% | -50.8% | +0.297% | 21/24 |
| ds k=4 | 16/24 | 50% | -40.9% | +0.834% | 16/24 |
| ds k=4 margin>5% | 20/24 | 25% | -17.5% | +0.285% | 20/24 |
| ds k=4 margin>10% | 23/24 | 6% | +6.5% | +0.054% | 23/24 |
| ds k=4 margin>20% | 24/24 | 2% | +10.7% | +0.000% | 24/24 |
| ds k=4 margin>40% | 24/24 | 0% | +12.5% | +0.000% | 24/24 |
| ds k=4 ratio LOO | 21/24 | 50% | -37.6% | +0.186% | 21/24 |
| stat k=4 mad_t LOO | 21/24 | 50% | -50.9% | +0.297% | 21/24 |
| ds k=8 | 16/24 | 50% | -49.1% | +0.707% | 16/24 |
| ds k=8 margin>5% | 20/24 | 33% | -33.3% | +0.285% | 20/24 |
| ds k=8 margin>10% | 22/24 | 12% | -7.8% | +0.108% | 22/24 |
| ds k=8 margin>20% | 24/24 | 2% | +2.2% | +0.000% | 24/24 |
| ds k=8 margin>40% | 24/24 | 0% | +3.9% | +0.000% | 24/24 |
| ds k=8 ratio LOO | 21/24 | 50% | -46.2% | +0.186% | 21/24 |
| stat k=8 mad_t LOO | 21/24 | 50% | -51.1% | +0.297% | 21/24 |
| prev margin>2% (MADP P1) | 24/24 | 31% | -30.1% | +0.000% | 24/24 |
| prev>2% and ds k=4 agree | 24/24 | 19% | -4.6% | +0.000% | 24/24 |
| prev>2% and ds k=8 agree | 24/24 | 23% | -17.1% | +0.000% | 24/24 |

