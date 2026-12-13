# Real-model test set

A fixed set of everyday models, built the way a user would build them. Use it to answer
one question about any engine change: **did real models get better, worse, or stay the same?**

The unit tests and the trial scenes check that the engine is correct. This set checks
what people actually see: the picture, the build time, the triangle count, the file size,
and the warnings.

## The models

| Model | Style | What it tests |
| --- | --- | --- |
| `phone` | clean product | rounded slab, glossy glass, brushed metal, a lit screen, tiny printed logo |
| `headphones` | clean product | curved band, soft cushions next to hard plastic, mirrored sides |
| `kettle` | kitchen | big polished metal curves (every bump shows), tapered spout, lid seam |
| `table-lamp` | home decor | smooth lathe shape, thin open fabric shade, brass, glowing bulb |
| `chair` | furniture | wood grain along every part, flat parts joined, tilted back, fabric cushion |
| `cake` | food | glossy frosting with drips, a cut showing inner layers, many toppings |
| `sword` | fantasy prop | long blade with truly sharp edges, wrapped grip, gem |
| `house` | architecture | big flat walls at building scale, recessed windows, roof overhang, glass |
| `potted-plant` | organic | thin curved leaves, many stems, rough clay |
| `character` | person | a face (eyes, lids, lips, ears), hair, hands, clothes with seams and buttons |
| `cloth-dining` | cloth | a tablecloth and a towel falling over a table and a chair, dishes on top |
| `sneaker` | clean product | a sole of two materials with tread, knit upper, laces, eyelets, printed logo |
| `kiez-laden` | cartoon scene | a whole shop with people, shelves and goods (the biggest model) |
| `roadster` | vehicle + character | car body, wheels, a driver, printed details |
| `creature` | rigged character | a skeleton and skin weights |
| `tea-tin` | printed ornament | gold scrolls and lettering printed on a tin |

The last four are frozen copies of files in `examples/`. They are copied, not imported,
so editing an example does not change the test set.

**Rules for the models:**

- Write them the way a normal user would, using only the public API.
- Do **not** change a model to dodge an engine problem. If a model shows a problem, the
  problem is the result. Fix the engine, not the model.
- If you must change a model (it was simply wrong), say so in the commit and save a new baseline.
- Most models are clean on purpose. Dirt and rust hide flaws, and most games need clean looks.

## Running it

The engine must be built first (`npm run build`, and
`cargo build --release -p codeto3d-cli` for the fast native engine).

```sh
node benchmarks/real-models/run.mjs                       # all models
node benchmarks/real-models/run.mjs --only phone,cake     # some of them
node benchmarks/real-models/run.mjs --save-baseline       # store these numbers as the new baseline
node benchmarks/real-models/run.mjs --engine ../other     # use another checkout's engine
```

For each model it runs `inspect`, `build` and `render --source glb` (a picture of the
exported file, the thing a game would load). Everything goes to
`benchmarks/real-models/out/<time>/`:

- `report.html`: one card per model with its picture, its numbers, and green or red
  changes against the baseline
- `results.json`: all the numbers
- `<model>.glb`, `<model>.png`, `<model>.inspect.json`

The terminal also lists each model whose numbers moved a lot against the baseline (30%
slower, 10% more or fewer triangles, more or fewer warnings, a model that now fails, or a
score that got worse, marked `WORSE`).

### The scoreboard

Each model also gets scores for how close its mesh looks to the true shape. Inspect
measures them when `CODETO3D_QUALITY` is set (the runner sets it). It samples every
triangle of the exported mesh at a few points and compares each point with the shape it
was made from. Lower is better for all of them:

| Score | What it means |
|---|---|
| `offBad` | % of the surface further from the true shape than the tolerance promises |
| `offMax` | the worst spot, in tolerances (often a knife edge thinner than a cell) |
| `lightMean` | how far the light is off on average, in degrees: the normal a renderer draws against the true one |
| `light99` | the light error that all but the worst 1% of the surface stays under |
| `lightBad` | % of the surface whose light is off by 10° or more (shows as stripes and blotches) |
| `materialWrong` | % of the surface whose triangle has another material than the true shape there (with textures, only glass and glow count: the pictures hold the rest) |
| `colorWrong` | % of the surface whose color is off by more than 0.1 (only without textures) |

The terminal line shows `off <offBad>%  light <lightMean>°/<light99>°  material <materialWrong>%  color <colorWrong>%`.
Every inspect report has the whole scene's scores under `quality` and each object's own.
The scores catch a change that quietly makes things worse. The pictures still decide
whether a change is good.

The run takes a few minutes. Most of the time goes to `kiez-laden` and `roadster`.

To see where a slow build spends its time, set `CODETO3D_TIMES=1` (native engine):
it prints how long each object and each of its steps took (the grid, simplifying,
flattening flat sides), and how long baking the textures took per object.

```sh
CODETO3D_TIMES=1 node packages/codeto3d/bin/codeto3d.js build benchmarks/real-models/models/roadster.ts -o /tmp/r.glb
```

## How to judge a change

Numbers alone are not enough: fewer triangles is only good if the model still looks right.
For every engine change, check:

1. **Nothing broke.** No model fails, and there are no new holes (`open edges`) or bad
   edges, and no new warnings that are wrong.
2. **Looks.** Open `report.html` next to the baseline report and compare the pictures.
   Give each model a score from 1 to 5 for:
   - **Shape:** does it look like the real thing? Are sharp edges sharp and round parts round?
   - **Surface:** clean shading, with no stripes, blotches, crumbs or lumps?
   - **Materials:** does metal look like metal, glass like glass, fabric like fabric?
   - **Not clay:** would it pass as a game asset, rather than a soft clay model?
3. **Cost.** Build time, triangles and file size went down, or stayed the same.
4. **Scores.** No model is marked `WORSE` on the scoreboard (or you looked and it is noise).

A change is good when the pictures are the same or better **and** nothing got worse.
A change that only helps one of the trial scenes and does nothing here is fine to keep,
but it is low priority.

After a change you keep, run it with `--save-baseline` and commit `baseline.json`, so the
next change is compared against it.

## Known problems the models show

Found while making and checking the models. Each is an engine problem to fix, not a
reason to change a model.

- **Low ridges cost triangles** (`sword`): since low ridges between flat faces stay
  sharp (the blade's 13 degrees), the sword has about a fifth more triangles.
- **Crumbs where two thin leaf edges cross** (`kiez-laden` plants): a tiny piece of a
  leaf edge is lost and warned about. True, but it depends on chance.
- **Very coarse cloth**: with points much further apart than the default (7 cm on a
  50 cm cloth), a box's corner can poke up between them, unseen by `inspect`.
- **Hair** (`character`):
  - Hair made of smoothly joined tubes melts into one shape; the `hair` pattern draws
    strands on it, but where they would run into the surface (a forelock facing
    forward) it stays plain.
