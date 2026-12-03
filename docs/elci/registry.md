# VVF canonical PAMPER artefact registry

The supplied `~/pamper-v0.0.1.zip` defines the canonical catalogue in `pamper/registry.py` (PAMPER 0.0.1, ELCI draft 0.1). Archive SHA-256: `4d07351f22067a1abca601a7ac1a2eed40672e73419fa689d8bc76b701a5e5ca`. This project uses its exact IDs, titles, domains and prerequisite lists. It contains 21 substantive mapped draft artefacts; 62 catalogue entries remain missing/planned. No artefact is approved and no full-framework compliance is claimed.

The project manifest is `.pamper/project.json` (local governance metadata, not included in this checkout); governance metadata is under `.pamper/records/`, and the canonical CLI reads human documents at `docs/<ID>.md`. Draft governance states are separate from technical evidence classifications. Existing engineering documents remain maintained sources, with supporting content copied into the canonical documents. They must be kept in sync.

| ID | Canonical artefact | Maintained evidence | Governance state |
|---|---|---|---|
| [P01](../P01.md) | Product Vision Exploration Summary | [docs/elci/product.md](../../docs/elci/product.md) | draft |
| [P03](../P03.md) | Product Requirements Directive | [docs/elci/product.md](../../docs/elci/product.md) | draft |
| [A01](../A01.md) | Architecture Vision Exploration Summary | [docs/elci/architecture.md](../../docs/elci/architecture.md) | draft |
| [A02](../A02.md) | Module Vision Overview Anthology | [docs/elci/architecture.md](../../docs/elci/architecture.md) | draft |
| [A03](../A03.md) | Technical Module Requirements Directive | [specs/reference-v0.md](../../specs/reference-v0.md) | draft |
| [A04](../A04.md) | Technical Module Fallback Requirements Directive | [specs/reference-v0.md](../../specs/reference-v0.md) | draft |
| [A09](../A09.md) | Third-party Dependency Evaluation | [docs/elci/management.md](../../docs/elci/management.md) | draft |
| [A14](../A14.md) | Technical Module Testing Directive | [docs/elci/execution.md](../../docs/elci/execution.md) | draft |
| [A15](../A15.md) | Technical Module Security Directive | [docs/elci/regulation.md](../../docs/elci/regulation.md) | draft |
| [A16](../A16.md) | Technical Module Benchmarking Directive | [docs/benchmark.md](../../docs/benchmark.md) | draft |
| [A23](../A23.md) | Technical Architectural Directive | [docs/elci/architecture.md](../../docs/elci/architecture.md) | draft |
| [M06](../M06.md) | Technical Deployment Directive | [docs/elci/execution.md](../../docs/elci/execution.md) | draft |
| [U05](../U05.md) | Data Ownership Vision Overview | [docs/elci/regulation.md](../../docs/elci/regulation.md) | draft |
| [U07](../U07.md) | Store-Your-Own-Data Vision | [docs/elci/regulation.md](../../docs/elci/regulation.md) | draft |
| [U08](../U08.md) | Data Sensitivity Handling Vision | [docs/elci/regulation.md](../../docs/elci/regulation.md) | draft |
| [U12](../U12.md) | Output Format and Shape Vision | [docs/elci/personalisation.md](../../docs/elci/personalisation.md) | draft |
| [U13](../U13.md) | Output Format and Shape Directive | [specs/reference-v0.md](../../specs/reference-v0.md) | draft |
| [E01](../E01.md) | Development Strategy and Schedule Roadmap (Deliver) | [docs/elci/management.md](../../docs/elci/management.md) | draft |
| [E21](../E21.md) | Resource Load Hypothesis | [docs/elci/personalisation.md](../../docs/elci/personalisation.md) | draft |
| [E22](../E22.md) | Resource Load Review | [docs/benchmark.md](../../docs/benchmark.md) | draft |
| [R01](../R01.md) | Legal and Regulatory Pre-development Review | [docs/elci/regulation.md](../../docs/elci/regulation.md) | draft |

## Missing / planned canonical artefacts

The following records and documents have not been authored. Their absence is reported by canonical validation; none is silently treated as approved, unnecessary or complete.

| ID | Domain | Canonical artefact |
|---|---|---|
| P02 | Product | Product Market Review Summary |
| A05 | Architecture | Module Candidate Language Exploration |
| A06 | Architecture | Module Candidate Language Benchmarking Directive |
| A07 | Architecture | Module Candidate Language Benchmarking Review |
| A08 | Architecture | Module Candidate Language Selection Review |
| A10 | Architecture | Third-party Vendor Scrutiny |
| A11 | Architecture | Forking Value Evaluation |
| A12 | Architecture | Baseline–Fork Projected Cost-Benefit Analysis |
| A13 | Architecture | Forking Strategy Directive |
| A17 | Architecture | Compositional Element Research Proposal |
| A18 | Architecture | Compositional Element Research Review |
| A19 | Architecture | Compositional Element Selection Summary |
| A20 | Architecture | Non-technical Architectural Vision Summary |
| A21 | Architecture | Architectural Vision Feasibility Review |
| A22 | Architecture | Architectural Vision Refinement Review |
| M01 | Management | Deployment Prospect Exploration Summary |
| M02 | Management | Deployment Pathway Strategy Guidance Review |
| M03 | Management | Deployment Pathway Prioritisation Review |
| M04 | Management | Deployment Platform Architectural Vision Anthology |
| M05 | Management | Client Software Architectural Vision Anthology |
| U01 | Personalisation | Addressable Market Research Proposal |
| U02 | Personalisation | Addressable Market Research Hypothesis |
| U03 | Personalisation | Addressable Market Research Summary |
| U04 | Personalisation | End User Requirements Refinements Directive |
| U06 | Personalisation | Consenting Data Sharing-Based Development and Delivery Optimisation Identification |
| U09 | Personalisation | In-house Data Storage Minimisation Vision |
| U10 | Personalisation | Client Device Optimisation Vision |
| U11 | Personalisation | Data Cannibalisation Vision |
| E02 | Execution | P95 Consumer-grade Device Simulation Benchmarking Criteria Document Anthology |
| E03 | Execution | Consumer-grade Device Simulation Proposal Anthology |
| E04 | Execution | Consumer-grade Device Simulation Review |
| E05 | Execution | P95 Enterprise-grade Device Simulation Benchmarking Criteria Document Anthology |
| E06 | Execution | Enterprise-grade Device Simulation Proposal Anthology |
| E07 | Execution | Enterprise-grade Device Simulation Review |
| E08 | Execution | Blndspot Optimisation |
| E09 | Execution | Non-critical Dependency Exhaust Vision |
| E10 | Execution | Non-critical Dependency Exhaust Directive |
| E11 | Execution | Critical Dependency Exhaust Vision |
| E12 | Execution | Critical Dependency Exhaust Security Directive |
| E13 | Execution | Critical Dependency Exhaust Handling Directive |
| E14 | Execution | Critical Dependency Exhaust Cannibalisation Directive |
| E15 | Execution | User-owned Cookie Vision |
| E16 | Execution | Platform-owned Cookie Vision |
| E17 | Execution | Cookie Performance Hypothesis |
| E18 | Execution | Cookie Refinement Directive |
| E19 | Execution | Cookie Declaration Strategy |
| E20 | Execution | Cookie Management Strategy |
| R02 | Regulation | Initial Regulator Communications Guidance |
| R03 | Regulation | Regulatory Response Protocol Directive |
| R04 | Regulation | Regulatory Failure Research Proposal |
| R05 | Regulation | Regulatory Failure Research Preliminary Findings |
| R06 | Regulation | Regulatory Failure Research Continuation Proposal |
| R07 | Regulation | Summary Regulatory Failure Findings Overview |
| R08 | Regulation | Competitor Regulatory Capture Risk Review |
| R09 | Regulation | Regulatory Loophole and Ambiguity Research Directive |
| R10 | Regulation | Multi-jurisdictional Regulatory Risk Mitigation Strategy |
| R11 | Regulation | Multi-jurisdictional Regulatory Risk Enhancement Mitigation Strategy |
| R12 | Regulation | Cross-jurisdictional Compliance Matrices |
| R13 | Regulation | Deterministic Regulatory Risk Tracking |
| R14 | Regulation | Rapid Regulatory Risk Analysis |
| R15 | Regulation | Rapid Regulatory Adjustment Strategy Exploration |
| R16 | Regulation | Rapid Regulatory Adjustment Strategy Confirmation |

## Canonical validation

Run the unchanged Python package from the supplied archive without installing it. For this session its four package files were copied to `/tmp/vvf-pamper-canonical/pamper/` for execution:

```sh
PYTHONDONTWRITEBYTECODE=1 PYTHONPATH=/tmp/vvf-pamper-canonical python3 -m pamper validate --path /home/sal/vvf
PYTHONDONTWRITEBYTECODE=1 PYTHONPATH=/tmp/vvf-pamper-canonical python3 -m pamper status --path /home/sal/vvf
```

Expected current validation result: exit 1 with 62 `missing record or document` findings. Metadata for the 21 present artefacts matches the canonical registry. Missing catalogue coverage is an open documentation requirement, not a codec test failure. The temporary package path is session-local; reproduce it from the named archive when absent.

Approvals require distinct decision owner and reviewer, real evidence, document SHA-256 and approved prerequisite hashes. No such sign-off has been invented. Before any approval, reconcile copied supporting content with maintained sources and complete the required research. Hypothesis, Implemented, Verified, Benchmarked and Production-qualified remain claim-specific evidence labels; a draft may cite verified tests without becoming approved.
