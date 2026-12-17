#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"
mkdir -p target/sce_sys
(cd target && python3 ../icon.py)
# Keep build outputs, including Paella's identity lock, in the build tree.
mkdir -p target/menu
cp menu/{app.gscene,paella.toml} target/sce_sys/icon0.png target/menu/
"${PAELLA:-paella}" build target/menu --target ps4 --format bundle --out target/menu-build --json >target/menu.json
python3 - <<'PY'
from pathlib import Path
import json,shutil,hashlib
d=Path(json.load(open('target/menu.json'))['report_dir'])
for name in ('evidence/goya_gamepad.h','evidence/gamepad.json','scene.pscn'):
    shutil.copyfile(d/name,Path('target')/Path(name).name)
data=json.load(open('target/gamepad.json'))
assert data['adapter_sha256']==hashlib.sha256(Path('target/goya_gamepad.h').read_bytes()).hexdigest()
assert {t['name'] for t in data['targets']}=={'files','picture','sound'}
PY
python3 font.py
cd target
for file in scene.pscn demo.vvf chime.vvfa; do
    xxd -i "$file" | sed 's/^unsigned/static const unsigned/' > "$file.h"
done
