# VVF — Revised Architecture Technical Directive

> **In short:** The architecture directive behind format versions 6 to 9 and the zone trees of version 15: shared scalar properties, zones, temporal curves and breaks. What was built, and what remains, is tracked in the reconciliation.

**Directive:** VVF-TD-002
**Classification:** Core architecture and implementation mandate
**Status:** Proposed for implementation. Implemented increments are tracked in the [reconciliation](VVF-TD-002-reconciliation.md): v6–v9 (Phases 02 and 04 in part) and v15 zone trees (Phase 03, 2026-12-01).
**Scope:** Compiler, bitstream, decoder, chromatic representation, procedural reconstruction, heterogeneous encoding and distributed execution.

## 1. Executive mandate

VVF shall evolve into a heterogeneous, procedurally reconstructed, spatially adaptive compiled video format.

The architecture shall reject the assumption that every pixel, frame, colour channel and spatial region requires an equivalent representational or computational commitment.

Instead, VVF shall compile visual information according to its intrinsic informational complexity, exploiting persistent properties, constrained colour spaces, geometric relationships, temporal continuity and procedural transformations.

The revised architecture shall operate according to seven fundamental principles:

1. **Contraction:** eliminate unused expressive capacity.
2. **Omission:** eliminate redundant assignments of persistent information.
3. **Derivation:** reconstruct information from geometric and mathematical relationships.
4. **Continuity:** express predictable temporal variation through curves.
5. **Localisation:** confine complex reconstruction to regions requiring it.
6. **Specialisation:** select the most efficient available encoding mechanism.
7. **Redistribution:** make computational capacity saved in simple regions available to complex regions.

VVF shall not require every component of a video to be represented through a single compression paradigm.

The compiler shall determine the most efficient admissible representation of each visual region, subject to deterministic reconstruction, fidelity, storage, memory and computational constraints.

## 2. Revised architectural overview

**Source media ingestion**

Decode · normalise · analyse

**Spatiotemporal scene analysis**

Colour dominance · motion · geometry · persistence

**Dynamic Zonalism**

Persistent, nested and complexity-classified zones

**DCSS / DCSE**

Adaptive colour spaces

**Null Classing**

Persistent information

**RBGW / Sub-spacing**

Chromatic concurrence

**Geometric Colour Bonds**

Relational colour

**Temporal Curves**

Procedural continuity

**Break Rules**

Exceptional variation

**Mixture-of-experts compiler**

Rate–distortion–complexity optimisation

Native VVF

Nested VVF

External codec payload

**VVF container and execution manifest**

**Local or distributed decoder**

Scheduled reconstruction · caching · compositing

**Final video output**

## 3. Architectural subsystem register

| Subsystem                    | Responsibility                                  | Priority |
| ---------------------------- | ----------------------------------------------- | -------- |
| Dynamic Zonalism (DZ)        | Spatial decomposition and complexity allocation | P0       |
| Null Classing (NC)           | Persistent property omission                    | P0       |
| DCSS                         | Dynamic colour-space contraction                | P0       |
| Temporal Curve Engine        | Predictable temporal reconstruction             | P0       |
| Break Rule Engine            | Exceptional variation handling                  | P0       |
| Zonal Compositor             | Deterministic output assembly                   | P0       |
| Mixture of Experts (MoE)     | Representation selection                        | P0       |
| DCSE                         | Temporal colour-space evolution                 | P1       |
| Geometric Colour Bonds (GCB) | Relational chromatic reconstruction             | P1       |
| RBGW                         | Chromatic concurrence and sub-spacing           | P1       |
| Monotonic Value Vectors      | Compact ordered value trajectories              | P1       |
| Nested VVF (NVVF)            | Recursive heterogeneous encoding                | P1       |
| Distributed Execution        | Multi-node reconstruction                       | P2       |

P0 denotes foundational implementation, P1 denotes advanced compression and P2 denotes execution scaling. These priorities are proposed engineering decisions, rather than verified implementation statuses.

## 4. Dynamic Zonalism

### 4.1 Purpose

Dynamic Zonalism shall constitute the primary spatial orchestration layer of VVF.

The compiler shall identify regions of visual information capable of being independently or hierarchically represented through reconstruction mechanisms of differing complexity.

Zones shall not be restricted to conventional rectangular blocks.

### 4.2 Segmentation criteria

Initial segmentation shall be driven by colour dominance and subsequently refined through:

- Chromatic variance and distribution.
- Luminance variance.
- Spatial and temporal entropy.
- Geometric coherence.
- Motion-vector coherence.
- Surface persistence.
- Occlusion and visibility.
- Transformation predictability.
- Estimated reconstruction cost.
- Perceptual significance.

Colour similarity alone shall not establish that two regions possess equivalent reconstruction complexity.

### 4.3 Zonal complexity classification

| Class | Meaning                  | Reconstruction basis                        |
| ----- | ------------------------ | ------------------------------------------- |
| Z0    | Persistent fill          | Null-classed constant properties            |
| Z1    | Static representation    | Persistent geometry, texture or colour      |
| Z2    | Simple procedural        | Single transformation or curve              |
| Z3    | Compound procedural      | Stacked transformations                     |
| Z4    | Dense reconstruction     | Curves, differentials and residuals         |
| Z5    | Specialist reconstruction| Complex residuals or external codec        |

Conceptual reconstruction complexity classes, not measured cost ratios.

### 4.4 Zonal capabilities

Every zone shall support, where applicable:

- Persistent identity across frames.
- Arbitrary spatial boundaries.
- Parent and child relationships.
- Independent colour-space selection.
- Independent transformation stacks.
- Explicit temporal validity.
- Visibility and occlusion rules.
- Independent encoding selection.
- Complexity promotion and demotion.
- Reconstruction cost estimation.
- Explicit dependency declarations.

### 4.5 Proposed logical schema

```text
struct ZoneDescriptor {
    id: ZoneId,
    parent: Option<ZoneId>,
    geometry: GeometryRef,
    lifetime: TemporalRange,
    complexity: ZoneClass,

    colour_space: ColourSpaceRef,
    null_scope: NullScopeRef,

    transforms: TransformStackRef,
    residual: Option<ResidualRef>,
    encoding: EncodingExpertRef,

    dependencies: Vec<ZoneId>,
    visibility: VisibilityRef,
    composition: CompositionRule,
    cost: ResourceEstimate,
}
```

This schema defines logical requirements rather than a final binary ABI.

### 4.6 Dynamic classification

Zones shall be capable of changing complexity classes throughout their lifetime.

For example, a body of water may progress from simple procedural reconstruction to specialist reconstruction during a breaking wave, before returning to its original class.

The compiler shall establish these transitions in advance where possible.

Class changes shall account for transition overhead, temporal stability and minimum beneficial duration. Excessive oscillation between classes shall be penalised.

### 4.7 Nested zonal reconstruction

A complex child zone shall not automatically promote its parent to a higher complexity class.

Nested zones localise expensive reconstruction to the smallest beneficial region.

### 4.8 Zonal admission rule

A proposed zone shall only be admitted when its reconstruction benefit exceeds its total incremental cost, including boundary representation, metadata, compositing, dependencies and residual information.

The compiler shall retain the ability to merge, subdivide or reject proposed zones.

## 5. Null Classing

### 5.1 Purpose

Null Classing shall eliminate the repeated representation of information whose validity persists across spatial or temporal boundaries.

An omitted property shall resolve to a previously established deterministic value or function.

Null shall not signify unknown, corrupt or unavailable information.

### 5.2 Null scopes

| Scope    | Validity                             |
| -------- | ------------------------------------ |
| Global   | Entire media asset                   |
| Scene    | Defined scene                        |
| Shot     | Continuous shot                      |
| Zone     | Persistent spatial zone              |
| Object   | Tracked geometric object             |
| Surface  | Object surface                       |
| Property | Individual reconstructable attribute |

### 5.3 Null types

| Type         | Resolution                         |
| ------------ | ---------------------------------- |
| Constant     | Return a fixed value               |
| Inherited    | Resolve from parent scope          |
| Differential | Resolve parent plus delta          |
| Curvilinear  | Evaluate temporal function         |
| Geometric    | Evaluate geometric relationship    |
| Chromatic    | Resolve through local colour space |

### 5.4 Illustrative representation

```text
scope shot_001 {
    null sky.colour = rgb(128, 197, 237)
    null grass.colour = rgb(101, 165, 76)

    zone sky {
        colour = implicit
        geometry = static
    }

    zone grass {
        colour = implicit
        geometry = static
    }

    at frame 240 {
        redefine sky.colour = curve(sunset_01)
    }
}
```

The syntax above is illustrative and does not prescribe a textual VVF language.

### 5.5 Mandatory behaviour

The compiler shall omit redundant property assignments without emitting individual null markers wherever membership and inheritance can be established implicitly.

Null definitions shall persist until:

- Explicit redefinition.
- Scope termination.
- Explicit invalidation.
- Replacement by a higher-precedence property.

The decoder shall distinguish inherited null values from transparent pixels, absent geometry, damaged payloads and unchanged framebuffer contents.

### 5.6 Universal null classing

Null Classing shall be designed as a general property mechanism supporting colour, luminance, opacity, position, geometry, velocity, texture references and transformation parameters.

Its implementation shall not be permanently restricted to chromatic information.

### 5.7 Random access

All independently seekable checkpoints shall contain or reference sufficient null-class state to reconstruct the requested frame without requiring unbounded historical playback.

## 6. Dynamic Colour Space Selection (DCSS)

### 6.1 Purpose

DCSS shall contract the representational capacity of a colour space to the actual requirements of its applicable visual region.

RGB and other standardised colour models shall remain supported interchange and output representations. They shall not impose unnecessary internal expressive capacity.

### 6.2 Supported colour-space geometries

**Axis-aligned bounded space**

Contract individual channel ranges.

**Rotational space**

Align axes with correlated colour distributions.

**Curvilinear space**

Encode positions along a colour manifold.

**Compound space**

Represent separated chromatic clusters independently.

The compiler shall additionally support discrete palettes and reduced-dimensional colour spaces.

### 6.3 Lossless contraction

For an integer-valued channel with observed minimum \(a\) and maximum \(b\), the required fixed-width representation is:

\[ B=\lceil\log_2(b-a+1)\rceil \]

Reconstruction shall be performed through:

\[ x=a+x' \]

Where \(x'\) is the encoded local channel value.

A channel containing a single persistent value may require zero per-sample bits.

### 6.4 Hierarchical colour spaces

Colour spaces shall be capable of inheriting from parent colour spaces.

```text
Universal colour space
 └── Video colour space
      └── Scene colour space
           ├── Sky colour space
           ├── Vegetation colour space
           └── Character colour space
                ├── Skin colour space
                └── Clothing colour space
```

Inherited transformations shall be bounded in depth and capable of being flattened during compilation or decoder initialisation.

### 6.5 Exceptional colour handling

Colours falling outside a contracted space shall be represented through explicit escape values, subordinate spaces, residuals or break rules.

Silent clipping shall be prohibited unless explicitly authorised by a lossy encoding profile.

### 6.6 Dynamic Colour Space Evolution (DCSE)

DCSE shall extend DCSS by allowing colour-space parameters to evolve through deterministic temporal functions.

Supported parameters may include:

- Channel origins and boundaries.
- Basis orientation.
- Scale and dimensionality.
- Curve control points.
- Cluster centres.
- Quantisation precision.

The compiler shall ensure that evolving colour spaces remain valid throughout their temporal domain.

A sunset shall therefore be capable of being represented as an evolving chromatic solution space rather than a sequence of independently defined colour spaces.

## 7. RBGW and chromatic sub-spacing

### 7.1 Purpose

RBGW shall provide an alternative chromatic representation based on the relative concurrence, dominance and distribution of constituent colour components.

The architecture shall investigate whether chromatic values can be more efficiently represented as positions within geometrically constrained solution spaces than through independent channel assignments.

### 7.2 Geometric representation

The compiler shall investigate the previously proposed superposition of a deltoid within a Reuleaux triangle, establishing distinct regions of chromatic concurrence.

Proposed geometric organisation. The precise mapping, dimensionality and quantisation rules require mathematical validation.

### 7.3 Implementation requirements

RBGW shall investigate:

- Dominant-channel and compound-channel classification.
- Saturation-weighted chromatic centroids.
- Sector-relative colour representation.
- Differential movement within chromatic sectors.
- Sector transition encoding.
- Independent luminance or intensity representation.
- Integration with DCSS and DCSE.

The compiler shall determine dominant chromatic characteristics from the observed distribution of relevant samples rather than arbitrary selection of the most saturated individual channel.

### 7.4 Mathematical correctness

The geometric representation shall not be assumed to provide compression merely because it occupies a smaller geometric area.

The implementation must demonstrate:

- A deterministic forward and inverse mapping.
- Sufficient dimensionality to represent the required colour information.
- Bounded reconstruction error.
- Efficient quantisation.
- Lower total encoded cost than competing representations.

A two-dimensional chromatic representation shall retain a separate intensity dimension or sufficient residual information where necessary.

RBGW shall remain an experimental encoding expert until these conditions are satisfied.

## 8. Geometric Colour Bonds (GCB)

### 8.1 Purpose

Geometric Colour Bonds shall represent chromatic variation as a relationship between geometric positions, surface characteristics, illumination and observational conditions.

An object shall be treated as a subject under lighting rather than an arbitrary collection of independently coloured pixels.

### 8.2 Reconstruction model

Where beneficial, observed colour shall be derived from:

\[ C(p,t)=F(A(p),L(p,t),N(p,t),V(t))+\epsilon(p,t) \]

Where:

| Variable       | Meaning                      |
| -------------- | ---------------------------- |
| \(A\)          | Intrinsic surface colour     |
| \(L\)          | Illumination characteristics |
| \(N\)          | Surface orientation          |
| \(V\)          | Observational conditions     |
| \(\epsilon\)   | Reconstruction residual      |

The function \(F\) shall be selected according to the applicable encoding expert and need not represent a physically complete lighting simulation.

### 8.3 Bond classification

The subsystem shall support spatial bonds, surface bonds, illumination bonds, observational bonds and temporal bonds.

For example, a rotating metallic object may retain a persistent intrinsic colour whilst its observable luminance and reflections change according to geometric relationships.

### 8.4 Reconstruction safeguards

The compiler shall not require physically accurate recovery of the original scene from raster footage.

Geometric and lighting properties inferred from source media shall be treated as compression hypotheses and validated against the decoded source.

Residual information shall preserve visual details that cannot be accurately derived.

## 9. Temporal Curve Engine

### 9.1 Purpose

The Temporal Curve Engine shall express coherent visual changes as continuous or piecewise mathematical trajectories rather than repeated independent samples.

### 9.2 Supported properties

Curves shall be applicable to colour, luminance, position, scale, rotation, opacity, geometry, colour-space parameters, illumination and zonal transformations.

### 9.3 Hierarchical differential curves

VVF shall support curves defined relative to other curves.

A scene-wide average luminance curve may establish a root trajectory, whilst zonal curves describe deviations from that trajectory.

\[ L_z(t)=L_s(t)+\Delta L_z(t) \]

Individual properties may subsequently derive their values from the applicable zonal curve.

Scene root

Positive zonal delta

Negative zonal delta

### 9.4 Monotonic Value Vectors

The engine shall support compact representations of monotonically increasing or decreasing sequences.

Where monotonicity can be established, the compiler shall investigate endpoint encoding, bounded increments, monotonic interpolation and differential control points.

A change in monotonic direction shall establish a new segment or explicit turning point.

### 9.5 Determinism

Curve evaluation shall define numerical precision, interpolation behaviour, rounding, endpoint handling, overflow behaviour and temporal sampling semantics.

Fixed-point or integer arithmetic shall be preferred for portable normative reconstruction where practical.

## 10. Break Rule Engine

### 10.1 Purpose

Break Rules shall represent localised deviations from otherwise valid procedural, chromatic or temporal reconstruction.

The presence of exceptional behaviour shall not automatically invalidate an efficient underlying representation.

Examples include glitter, specular reflections, isolated particles, temporary colour changes, transient shadows and abrupt localised motion.

### 10.2 Differential break rules

Break rules shall themselves support differential representation.

A population of exceptional pixels may share a common exceptional luminance trajectory, with individual exceptions represented as deviations from that trajectory.

Persistent root curve

Exceptional micro-curves

### 10.3 Break rule schema

```text
struct BreakRule {
    id: BreakRuleId,
    target: PropertyRef,
    spatial_domain: GeometryRef,
    temporal_domain: TemporalRange,

    operation: BreakOperation,
    reference: Option<PropertyRef>,
    trajectory: CurveRef,

    priority: u16,
    expiry: ExpiryRule,
}
```

### 10.4 Mandatory constraints

Break rules shall have bounded temporal validity, explicit precedence, deterministic overlap resolution and defined expiry behaviour.

Upon expiry, the underlying representation shall resume without requiring redundant reassignment.

Where exception density becomes excessive, the compiler shall evaluate zonal promotion or alternative encoding.

## 11. Procedural transformation stacks

### 11.1 Purpose

Transformation stacks shall permit visual regions to be reconstructed through compositions of simple mathematical operations.

A static object shall not require repeated encoding merely because its observable position, dimensions, orientation or colour changes.

### 11.2 Supported transformations

| Category   | Operations                            |
| ---------- | ------------------------------------- |
| Spatial    | Translation, rotation, scaling, skew  |
| Geometric  | Morphing, deformation, clipping       |
| Chromatic  | Colour mapping, saturation, luminance |
| Surface    | Texture mapping, illumination         |
| Visibility | Opacity, masking, occlusion           |
| Temporal   | Curve evaluation, timed substitution  |

### 11.3 Optimisation

The compiler shall evaluate transformation fusion, redundant operation elimination, precomputation, cached reconstruction and differential parameter storage.

Transformation order shall be explicitly defined.

Operations shall only be reordered when mathematical equivalence can be demonstrated within the applicable fidelity profile.

## 12. Mixture-of-experts encoding architecture

### 12.1 Purpose

VVF shall employ a compile-time mixture-of-experts architecture capable of selecting between native procedural representations and specialist conventional encoding mechanisms.

VVF shall not force native encoding upon information that another mechanism represents more efficiently.

### 12.2 Expert register

| Expert              | Primary responsibility              |
| ------------------- | ----------------------------------- |
| Null expert         | Persistent properties               |
| Palette expert      | Discrete colour populations         |
| DCSS expert         | Constrained colour distributions    |
| RBGW expert         | Chromatic concurrence               |
| Curve expert        | Predictable temporal behaviour      |
| Geometry expert     | Persistent shapes and motion        |
| GCB expert          | Relational colour                   |
| Differential expert | Predictable residual variation      |
| Break expert        | Sparse exceptions                   |
| Raster expert       | General raster representation       |
| AV1 expert          | Conventional video compression      |
| NVVF expert         | Recursive heterogeneous composition |

The expert register shall be extensible and versioned.

### 12.3 Expert selection

The compiler shall evaluate eligible experts against the same source domain and applicable quality requirements.

Selection shall account for encoded size, reconstruction fidelity, decoding latency, memory, energy expenditure, metadata and dependencies.

The classifier may shortlist candidates, but final selection shall be supported by measured or conservatively bounded reconstruction costs.

### 12.4 Optimisation objective

\[ J=R+\lambda D+\mu C+\nu M+\rho E \]

Where:

| Symbol  | Optimisation variable        |
| ------- | ---------------------------- |
| \(R\)   | Total encoded size           |
| \(D\)   | Reconstruction distortion    |
| \(C\)   | Computational expenditure    |
| \(M\)   | Peak memory requirements     |
| \(E\)   | Estimated energy expenditure |

Weights shall be configurable through encoding profiles and normalised appropriately.

Hard fidelity and resource limits shall take precedence over the weighted objective.

### 12.5 Never-bigger admission

The compiler shall retain a reference encoding against which proposed optimisations can be evaluated.

An optimisation operating under a size-priority profile shall not be admitted if its complete encoded representation exceeds the reference representation at equivalent required fidelity.

This guarantee shall include metadata, masks, indices, padding and dependencies.

Other profiles may explicitly accept increased size in exchange for improved decoding performance, quality or energy efficiency.

## 13. Nested VVF (NVVF)

### 13.1 Purpose

NVVF shall permit independently encoded visual domains to be embedded within a parent VVF representation.

A scene may therefore contain multiple independently optimised reconstruction paradigms.

**Parent VVF scene**

Shared timeline, composition and execution manifest

**Native zone — sky**

Null Classing + DCSS

**Native zone — character**

Geometry + transformation stacks

**Nested VVF — face**

Curves + differential reconstruction

**Specialist zone — turbulent water**

Embedded AV1 payload + compositing mask

### 13.2 External codec integration

External codec payloads shall possess explicit declarations of:

- Codec identity and version.
- Encoded dimensions and temporal domain.
- Colour metadata.
- Spatial mapping and compositing rules.
- Reference-frame dependencies.
- Random-access characteristics.
- Decoder capability requirements.

External codec regions may require rectangular encoded surfaces and associated masks. Their full cost shall be included in expert selection.

### 13.3 Recursion safeguards

NVVF shall enforce maximum nesting depth, bounded dependency expansion, cycle detection, aggregate memory limits and explicit ownership of reconstruction state.

## 14. VVF container and bitstream

### 14.1 Proposed section architecture

| Section            | Identifier | Responsibility                  |
| ------------------ | ---------- | --------------------------------|
| Header             | `HEAD`     | Version and capabilities        |
| Timeline           | `TIME`     | Temporal organisation           |
| Scene index        | `SCNE`     | Scene and shot boundaries       |
| Zone directory     | `ZONE`     | Spatial decomposition           |
| Geometry           | `GEOM`     | Shapes and boundaries           |
| Colour spaces      | `CSPC`     | DCSS and DCSE                   |
| Null classes       | `NULL`     | Persistent property definitions |
| Chromatic geometry | `CHRM`     | RBGW representations            |
| Colour bonds       | `BOND`     | Geometric colour relationships  |
| Curves             | `CURV`     | Temporal trajectories           |
| Monotonic vectors  | `MONO`     | Ordered value sequences         |
| Transformations    | `XFRM`     | Procedural operations           |
| Break rules        | `BRKS`     | Exceptional behaviour           |
| Residuals          | `RESD`     | Reconstruction corrections      |
| Expert registry    | `EXPT`     | Encoding mechanism declarations |
| Nested payloads    | `NVVF`     | Recursive representations       |
| External payloads  | `CODE`     | Specialist codec streams        |
| Checkpoints        | `CHKP`     | Seekable reconstruction state   |
| Execution manifest | `EXEC`     | Reconstruction scheduling       |
| Integrity          | `HASH`     | Integrity verification          |

These identifiers are proposed. They shall be reconciled with the existing VVF container specification before implementation.

### 14.2 Bitstream requirements

The bitstream shall support version negotiation, explicit endianness, bounded section lengths, capability declarations, deterministic parsing, optional extension skipping and mandatory extension rejection.

Normative reconstruction shall not depend on undocumented decoder behaviour.

Integrity checks shall detect corruption without permitting malformed data to initiate unbounded computation or allocation.

## 15. Decoder architecture

### 15.1 Execution model

The decoder shall operate as a deterministic dependency-aware reconstruction engine.

Container validation and parsing

Checkpoint and persistent state restoration

Dependency graph and zonal scheduling

Cached zones

Procedural zones

Specialist zones

Residual and break-rule application

Visibility resolution and composition

Output colour conversion and presentation

### 15.2 Persistent zone caching

Zones whose reconstructed output remains valid shall be eligible for reuse.

Cache invalidation shall be driven by changes in applicable properties, dependencies, visibility, transformations and output configuration.

A cached sky shall not require repeated procedural reconstruction simply because an unrelated foreground object changes.

The decoder must nevertheless account for framebuffer writes, compositing and display bandwidth.

### 15.3 Computational redistribution

The decoder shall distinguish between spatial coverage and reconstruction cost.

The execution scheduler shall prioritise work according to dependency order, presentation deadlines and estimated resource requirements.

**Illustrative zonal resource redistribution**

Scene coverage: 80% simple regions / 20% complex regions; available reconstruction budget 100 units. Assuming simple regions cost 10% of uniform reconstruction and all savings are transferable, simple-zone expenditure is 8 units, leaving roughly 4.6× capacity for complex regions.

Hypothetical 100-unit budget, assuming simple regions cost 10% of uniform reconstruction and all savings are transferable. Not a performance benchmark.

The decoder shall support both energy-minimising and performance-oriented scheduling.

A conformant decoder shall not silently alter normative reconstruction quality to meet resource limits. Reduced-quality output shall require an explicitly supported alternate representation or quality profile.

## 16. Distributed reconstruction

### 16.1 Purpose

VVF shall support optional reconstruction across multiple local processors or authorised networked devices.

Dynamic Zonalism shall provide independently schedulable work units wherever dependency constraints permit.

### 16.2 Execution architecture

**Host decoder**

Timeline · scheduling · state ownership

CPU

Nulls and curves

GPU

Geometry and transforms

Remote node

Complex reconstruction

**Host compositor**

Consolidation and presentation

### 16.3 Transportation budget

Distributed reconstruction shall account for startup buffering, network latency, transfer bandwidth, synchronisation and returned output size.

Remote execution shall only be selected when its expected benefit exceeds transportation and coordination overhead.

Returning raw reconstructed regions shall not be mandatory where compact intermediate results provide a superior transportation cost.

### 16.4 Failure handling

The host shall retain authoritative timeline and composition state.

Node failure, delayed results or disconnection shall trigger a bounded recovery strategy using local reconstruction, reassignment, buffering or an explicitly supported fallback.

Remote nodes shall not be required for baseline VVF conformance.

## 17. Encoding profiles

The compiler shall expose explicit optimisation profiles rather than treating all deployment environments as equivalent.

| Profile | Primary objective                  |
| ------- | ---------------------------------- |
| VVF-L   | Lossless reconstruction            |
| VVF-Q   | Maximum perceptual fidelity        |
| VVF-S   | Minimum storage                    |
| VVF-P   | Minimum decoding latency           |
| VVF-E   | Minimum energy expenditure         |
| VVF-C   | Constrained hardware compatibility |
| VVF-D   | Distributed reconstruction         |
| VVF-H   | Balanced heterogeneous encoding    |

Profiles shall define admissible experts, distortion limits, numerical precision, dependency depth, memory limits and reconstruction budgets.

The compiler may produce multiple representations from a shared source analysis pass.

## 18. Benchmarking and validation

### 18.1 Reference competitors

VVF shall be evaluated against established video codecs, including AV1, HEVC, H.264 and VP9, with VVC included where suitable reference implementations are available.

Comparisons shall use equivalent source material, resolution, frame rate, colour handling and quality requirements.

### 18.2 Benchmark corpus

- **Traditional animation** — Null Classing, static geometry and palettes
- **Motion graphics** — Procedural transformation stacks
- **Screen recordings** — Persistence and sparse changes
- **Natural landscapes** — DCSS and Dynamic Zonalism
- **Sunsets and lighting transitions** — DCSE and temporal curves
- **Sports broadcasts** — Background persistence and complex foregrounds
- **Live-action cinema** — Geometric Colour Bonds and heterogeneous encoding
- **Water, smoke and particles** — Break rules and specialist fallback
- **Film grain and random noise** — Worst-case behaviour and admission controls

### 18.3 Mandatory metrics

| Metric                | Measurement                            |
| --------------------- | -------------------------------------- |
| Compression           | Complete encoded bytes                 |
| Visual fidelity       | PSNR, SSIM, VMAF and visual inspection |
| Decoding speed        | Frames per second                      |
| Frame latency         | Median, p95 and p99                    |
| Energy                | Joules per reconstructed frame         |
| Memory                | Peak and sustained residency           |
| Startup               | Time to first presented frame          |
| Seeking               | Random-access reconstruction latency   |
| Compilation           | Wall-clock time and peak memory        |
| Distributed execution | Transport and coordination overhead    |

Lossless profiles shall additionally require exact reconstructed sample equality.

### 18.4 Proposed engineering targets

These are initial research targets, not established VVF performance results.

| Benchmark domain            | Target size reduction vs AV1 at matched quality |
| --------------------------- | ----------------------------------------------- |
| Traditional animation       | 30%+                                            |
| Motion graphics             | 30%+                                            |
| Screen recordings           | 25%+                                            |
| Structured natural scenes   | 10%+                                            |
| General live-action footage | Competitive parity                              |
| Highly stochastic footage   | Minimise regression through fallback            |

The compiler shall not be declared superior to AV1 on the basis of raw RGB savings, isolated microbenchmarks or selectively favourable footage.

### 18.5 Ablation testing

Each major subsystem shall be independently switchable during benchmarking.

The benchmark suite shall compare baseline VVF against successive introduction of DCSS, Null Classing, Dynamic Zonalism, temporal curves, break rules, GCB, RBGW and mixture-of-experts selection.

This shall establish whether each mechanism provides independent or complementary value.

## 19. Implementation roadmap

1. **Foundation and compatibility** — Container contracts · deterministic arithmetic · baseline measurements. Establish existing VVF compatibility, reference encoding, decoder contracts and benchmark infrastructure.
2. **Persistent chromatic representation** — Null Classing · bounded DCSS · state checkpoints. Demonstrate exact reconstruction of static and persistent colour properties.
3. **Dynamic Zonalism** — Segmentation · persistent identity · nested zones · composition. Establish spatially differentiated reconstruction and caching.
4. **Procedural reconstruction** — Curves · monotonic vectors · transformation stacks · break rules. Demonstrate predictable motion and chromatic variation with sparse exceptions.
5. **Heterogeneous encoding** — Mixture of experts · NVVF · AV1 fallback. Establish measured expert selection and complete-payload admission rules.
6. **Advanced chromatic architecture** — RBGW · DCSE · Geometric Colour Bonds. Validate mathematical representations and their incremental compression benefits.
7. **Execution scaling** — Parallel scheduling · distributed reconstruction · hardware optimisation. Establish bounded resource consumption and cross-device execution.
8. **Enterprise qualification** — Conformance · security · interoperability · reproducible benchmarks. Establish release readiness through independently reproducible evidence.

## 20. Enterprise acceptance gates

- **VVF-G01** — Deterministic reconstruction across supported architectures
- **VVF-G02** — Exact sample equality under lossless profiles
- **VVF-G03** — Correct null inheritance and scope termination
- **VVF-G04** — Correct colour-space contraction and escape handling
- **VVF-G05** — Deterministic nested zonal composition
- **VVF-G06** — Correct occlusion and previously obscured surface recovery
- **VVF-G07** — Bounded curve and transformation evaluation
- **VVF-G08** — Correct break-rule application and expiry
- **VVF-G09** — Measured expert selection including complete metadata costs
- **VVF-G10** — Random access without unbounded historical reconstruction
- **VVF-G11** — Bounded memory, recursion and dependency expansion
- **VVF-G12** — Malformed-bitstream rejection and fuzz-testing qualification
- **VVF-G13** — Reproducible matched-quality codec benchmarks
- **VVF-G14** — Distributed execution failure recovery
- **VVF-G15** — Versioned bitstream and decoder conformance specification

All gates are initially unverified. Mark them complete only when supporting implementation evidence exists.

## 21. Technical risk register

| Risk                                 | Severity    | Required mitigation                             |
| ------------------------------------ | ----------- | ----------------------------------------------- |
| Zonal metadata exceeds savings       | High        | Complete-cost admission                         |
| Segmentation instability             | High        | Persistent identity and temporal regularisation |
| Boundary artefacts                   | High        | Residuals and deterministic composition         |
| Incorrect inferred geometry          | High        | Reconstruction validation                       |
| Chromatic mapping loses information  | High        | Invertibility and error testing                 |
| Decoder complexity proliferation     | High        | Bounded expert contracts                        |
| Excessive compilation time           | Medium–High | Candidate pruning and search budgets            |
| Random-access degradation            | High        | Explicit state checkpoints                      |
| Hardware acceleration disadvantage   | High        | Vectorisation and accelerator backends          |
| Distributed transport bottlenecks    | High        | Cost-aware scheduling                           |
| Malicious procedural payloads        | Critical    | Bounded execution and validation                |
| External codec licensing obligations | Medium–High | Dependency and distribution review              |

Particular attention shall be paid to hardware decoding. Established codecs benefit from dedicated silicon, meaning that a smaller VVF file does not necessarily produce lower energy consumption or faster playback.

## 22. Architectural non-negotiables

The revised VVF architecture shall prohibit:

- Repeated encoding of information that can be more efficiently inherited.
- Unbounded procedural execution.
- Unbounded reconstruction dependencies.
- Undeclared colour-space transformations.
- Silent loss of fidelity outside authorised profiles.
- Mandatory network dependencies for baseline playback.
- Expert selection that ignores metadata and composition costs.
- Unsupported claims of compression or performance superiority.

The implementation shall favour simple, verifiable mathematical representations over sophisticated mechanisms that cannot demonstrate measurable benefit.

## 23. Strategic architectural distinction

| Conventional video coding emphasis           | Revised VVF emphasis                       |
| -------------------------------------------- | ------------------------------------------ |
| Compress observed samples                    | Compile reconstructable visual information |
| Block-oriented prediction                    | Persistent hierarchical zones              |
| Standardised internal colour representations | Content-specific colour spaces             |
| Repeated prediction of persistent content    | Declarative property inheritance           |
| Motion compensation                          | General procedural transformation          |
| Residual correction                          | Hierarchical curves and break rules        |
| Single primary codec architecture            | Heterogeneous encoding experts             |
| Frame-oriented reconstruction                | Dependency-oriented reconstruction         |

These distinctions describe architectural emphasis rather than exclusive capabilities. Conventional codecs already implement sophisticated prediction, adaptive partitioning, palette coding and redundancy elimination.

VVF's proposed advantage is the integration of these broader representational mechanisms into a single compiled, heterogeneous reconstruction architecture.

## 24. Final engineering mandate

The revised VVF shall be developed around the following representational order:

1. **Can the information be omitted?** — Null Classing
2. **Can its expressive capacity be contracted?** — DCSS and RBGW
3. **Can it be derived from existing information?** — Geometric Colour Bonds
4. **Can its variation be expressed procedurally?** — Curves and transformation stacks
5. **Can its exceptions be isolated?** — Break Rules
6. **Can its complexity be spatially contained?** — Dynamic Zonalism
7. **Can another encoding mechanism represent it better?** — Mixture of Experts and NVVF

This order shall serve as a conceptual optimisation strategy, not a rigid requirement to execute every mechanism sequentially. The compiler shall remain capable of jointly optimising interacting representations.

**VVF shall expend representational and computational resources in proportion to the irreducible complexity of visual information, rather than its spatial coverage or temporal duration.**

### Directive qualification

This directive consolidates the revised VVF architecture, including the recent chromatic, geometric, procedural and distributed reconstruction proposals. The subsystem abbreviations, logical schemas, section identifiers, complexity classes, implementation priorities and benchmark targets are proposed engineering decisions.

The current repository has not been inspected for this directive. Existing implementation compatibility, mathematical correctness of RBGW and actual performance against AV1 therefore remain to be verified.
