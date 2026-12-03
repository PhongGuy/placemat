# Placemat Hand: provenance

`PlacematHand-Regular.ttf` is Excalifont, Excalidraw's hand-drawn font, with its seven web
subsets merged into one TrueType file, the `kern` and `liga` features removed, and the family
renamed to "Placemat Hand". It is a Modified Version of Excalifont under the SIL Open Font
License 1.1, renamed because the upstream name table says "Excalifont is a trademark of
Excalidraw" (the copyright line declares no Reserved Font Name), so the family stays clear of
that trademark. The copyright notice (name ID 0) is kept verbatim:

    Copyright (c) 2024 by Excalidraw. All rights reserved.

## Upstream

- Repository: https://github.com/excalidraw/excalidraw
- Commit: `548eff0c3dedbee7a1839f66940098e65d9446a2`
- Listing: https://api.github.com/repos/excalidraw/excalidraw/contents/packages/excalidraw/fonts/Excalifont?ref=548eff0c3dedbee7a1839f66940098e65d9446a2
- Subsets:
  - https://raw.githubusercontent.com/excalidraw/excalidraw/548eff0c3dedbee7a1839f66940098e65d9446a2/packages/excalidraw/fonts/Excalifont/Excalifont-Regular-349fac6ca4700ffec595a7150a0d1e1d.woff2
  - https://raw.githubusercontent.com/excalidraw/excalidraw/548eff0c3dedbee7a1839f66940098e65d9446a2/packages/excalidraw/fonts/Excalifont/Excalifont-Regular-3f2c5db56cc93c5a6873b1361d730c16.woff2
  - https://raw.githubusercontent.com/excalidraw/excalidraw/548eff0c3dedbee7a1839f66940098e65d9446a2/packages/excalidraw/fonts/Excalifont/Excalifont-Regular-41b173a47b57366892116a575a43e2b6.woff2
  - https://raw.githubusercontent.com/excalidraw/excalidraw/548eff0c3dedbee7a1839f66940098e65d9446a2/packages/excalidraw/fonts/Excalifont/Excalifont-Regular-623ccf21b21ef6b3a0d87738f77eb071.woff2
  - https://raw.githubusercontent.com/excalidraw/excalidraw/548eff0c3dedbee7a1839f66940098e65d9446a2/packages/excalidraw/fonts/Excalifont/Excalifont-Regular-a88b72a24fb54c9f94e3b5fdaa7481c9.woff2
  - https://raw.githubusercontent.com/excalidraw/excalidraw/548eff0c3dedbee7a1839f66940098e65d9446a2/packages/excalidraw/fonts/Excalifont/Excalifont-Regular-b9dcf9d2e50a1eaf42fc664b50a3fd0d.woff2
  - https://raw.githubusercontent.com/excalidraw/excalidraw/548eff0c3dedbee7a1839f66940098e65d9446a2/packages/excalidraw/fonts/Excalifont/Excalifont-Regular-be310b9bcd4f1a43f571c46df7809174.woff2
- Virgil credit: https://raw.githubusercontent.com/excalidraw/virgil/main/README.md
  ("created by Ellinor Rapp")

Subset hashes (`sha256sum`); each file's git blob SHA also matched the listing:

```text
18ea9be1dd6b5a67b057f44eba8e34cb290f88308c272bcf35c79c1a220d0d7b  Excalifont-Regular-3f2c5db56cc93c5a6873b1361d730c16.woff2
c96649a5f96e2faa9143ee94e5b590b5afb08092f8d67c67f09cef332d66e4a7  Excalifont-Regular-41b173a47b57366892116a575a43e2b6.woff2
a0637cff365c7344d2f7a15905a1f74dceaf56b5ac2ff913d150358bed6921f0  Excalifont-Regular-349fac6ca4700ffec595a7150a0d1e1d.woff2
b004007be100261e58188cf8a0f7e850e997702f35d57110915995cd880e49f1  Excalifont-Regular-623ccf21b21ef6b3a0d87738f77eb071.woff2
e4423b318e11432aff2e6e865e300b7ca270f92321a3f56632268fede01c1b48  Excalifont-Regular-a88b72a24fb54c9f94e3b5fdaa7481c9.woff2
b424d16da4398be3e9852857a54ff70e043c8e2ec5c4444dbf7f88d7469b9859  Excalifont-Regular-b9dcf9d2e50a1eaf42fc664b50a3fd0d.woff2
4fb8ad69be9aeac5664d99e5aa3a68a27ea40c98943b80387f7cd55c034fcc93  Excalifont-Regular-be310b9bcd4f1a43f571c46df7809174.woff2
```

## Tools

```text
python 3.14.10
fonttools 4.69.1
brotli 1.1.0
```

fontTools prints "Installed brotli does not support output_buffer_limit" once per subset with
brotli 1.1.0; the warning is about bounded decompression of untrusted input and does not
change the output.

## Commands

```bash
# Step 1: scratch directories (downloads, venv, scripts and outputs kept apart) and tools.
D=$HOME/.cache/placemat-scratch-hand-font-dl
V=$HOME/.cache/placemat-scratch-hand-font-venv
T=$HOME/.cache/placemat-scratch-hand-font-tools
O=$HOME/.cache/placemat-scratch-hand-font-out
mkdir "$D" "$V" "$T" "$O" && mkdir "$O/ttf"
R=$(git rev-parse --show-toplevel)
cd "$T"
python3 -m venv "$V/venv"
"$V/venv/bin/python" -m pip install --disable-pip-version-check 'fonttools==4.69.1' 'brotli==1.1.0'
"$V/venv/bin/python" -I -c 'import sys, importlib.metadata as m; print("python", sys.version.split()[0]); print("fonttools", m.version("fonttools")); print("brotli", m.version("brotli"))' | tee "$O/versions.txt"

# Step 2: names.py, merge.py and check.py (below) written into $T.

# Step 3: list and download the subsets at the pinned commit.
REF=548eff0c3dedbee7a1839f66940098e65d9446a2
UA='placemat-research (+https://github.com)'
DIR=packages/excalidraw/fonts/Excalifont
curl -fsS -A "$UA" -o "$O/listing.json" "https://api.github.com/repos/excalidraw/excalidraw/contents/$DIR?ref=$REF"
"$V/venv/bin/python" -I "$T/names.py" "$O/listing.json" >"$O/names.txt"
while read -r n; do
  curl -fsS -A "$UA" -o "$D/$n" "https://raw.githubusercontent.com/excalidraw/excalidraw/$REF/$DIR/$n"
done <"$O/names.txt"
(cd "$D" && sha256sum -- *.woff2) | tee "$O/subsets.sha256"

# Step 4: merge, check, install.
"$V/venv/bin/python" -I "$T/merge.py" "$O/PlacematHand-Regular.ttf" "$O/ttf" "$D"/*.woff2 | tee "$O/merge.log"
"$V/venv/bin/python" -I "$T/check.py" "$O/PlacematHand-Regular.ttf" | tee "$O/check.txt"
mkdir -p "$R/assets/fonts/hand"
cp -f "$O/PlacematHand-Regular.ttf" "$R/assets/fonts/hand/"
sha256sum "$R/assets/fonts/hand/PlacematHand-Regular.ttf"

# Step 5: confirm the Virgil credit merge.py writes.
curl -fsS -A "$UA" https://raw.githubusercontent.com/excalidraw/virgil/main/README.md
```

### names.py

```python
"""Print the woff2 file names in a GitHub contents listing, one per line; exit 1 unless seven."""
import json
import re
import sys

SAFE = re.compile(r"^[A-Za-z0-9._-]+\.woff2$")

with open(sys.argv[1], encoding="utf-8") as f:
    listing = json.load(f)
names = sorted(e["name"] for e in listing if e.get("type") == "file" and e["name"].endswith(".woff2"))
bad = [n for n in names if not SAFE.match(n)]
if bad or len(names) != 7:
    sys.exit(f"expected seven safe woff2 names, got {names!r} (unsafe: {bad!r})")
print("\n".join(names))
```

### merge.py

```python
"""Merge Excalifont's woff2 subsets into one TrueType font named Placemat Hand, without the
kern and liga features. Usage: merge.py OUT.ttf TTF_DIR SUBSET.woff2..."""
import sys
from pathlib import Path

from fontTools.merge import Merger
from fontTools.subset import Options, Subsetter
from fontTools.ttLib import TTFont

DROP = {"kern", "liga"}
KEEP = {"locl", "mark", "mkmk", "ordn", "zero"}
FAMILY_IDS = {1, 3, 4, 6, 16, 17, 18, 21, 22, 25}
POSTSCRIPT_IDS = {3, 6, 25}
VIRGIL_BY = "Ellinor Rapp"


def features(font):
    tags = set()
    for t in ("GSUB", "GPOS"):
        if t in font and font[t].table.FeatureList:
            tags |= {r.FeatureTag for r in font[t].table.FeatureList.FeatureRecord}
    return tags


def main(out, ttf_dir, sources):
    ttfs, union = [], set()
    for src in sources:
        f = TTFont(src, recalcTimestamp=False)
        if f.flavor != "woff2" or "glyf" not in f:
            sys.exit(f"{src}: expected woff2 with TrueType outlines")
        print(src, "glyphs", len(f.getGlyphOrder()), "features", sorted(features(f)))
        union |= set(f.getBestCmap())
        f.flavor = None
        p = Path(ttf_dir) / (Path(src).stem + ".ttf")
        f.save(p)
        ttfs.append(str(p))

    font = Merger().merge(ttfs)
    found = features(font)
    print("merged features", sorted(found))
    if found - DROP != KEEP:
        sys.exit(f"upstream features changed: {sorted(found)}; stop and report")
    if set(font.getBestCmap()) != union:
        sys.exit("the merge lost or gained codepoints; stop and report")

    # Subsetting to every mapped codepoint with only KEEP's features drops the kern and liga
    # feature records, the lookups only they used, the legacy kern table, and glyphs that only
    # those lookups or duplicate subset copies reached.
    opts = Options()
    opts.layout_features = sorted(KEEP)
    opts.layout_scripts = ["*"]
    opts.name_IDs = ["*"]
    opts.name_languages = ["*"]
    opts.name_legacy = True
    opts.notdef_outline = True
    opts.glyph_names = True
    opts.legacy_kern = False
    opts.hinting = True
    sub = Subsetter(opts)
    sub.populate(unicodes=sorted(union))
    sub.subset(font)
    if features(font) != KEEP or "kern" in font:
        sys.exit(f"features after subsetting: {sorted(features(font))}")
    if set(font.getBestCmap()) != union:
        sys.exit("subsetting lost codepoints; stop and report")

    name = font["name"]
    if name.getDebugName(1) != "Excalifont":
        sys.exit(f"unexpected family {name.getDebugName(1)!r}; stop and report")
    designer = name.getDebugName(9) or name.getDebugName(8) or "the Excalidraw authors"
    for rec in name.names:
        text = rec.toUnicode()
        if rec.nameID in FAMILY_IDS and "Excalifont" in text:
            new = "PlacematHand" if rec.nameID in POSTSCRIPT_IDS else "Placemat Hand"
            rec.string = text.replace("Excalifont", new)
    name.removeNames(nameID=10)
    name.setName(
        "Placemat Hand is a Modified Version of Excalifont under the SIL Open Font License 1.1: "
        "Excalidraw's seven web subsets merged into one font, with kerning and ligatures removed. "
        f"Excalifont is by {designer}; it succeeds Virgil, by {VIRGIL_BY}.",
        10, 3, 1, 0x409,
    )
    for want_id, want in ((1, "Placemat Hand"), (6, "PlacematHand-Regular")):
        if name.getDebugName(want_id) != want:
            sys.exit(f"name ID {want_id} is {name.getDebugName(want_id)!r}, want {want!r}")

    font.recalcTimestamp = False
    font.save(out)
    print("wrote", out)


if __name__ == "__main__":
    main(sys.argv[1], sys.argv[2], sys.argv[3:])
```

### check.py

```python
"""Print what PROVENANCE.md records about a built font: size, glyph and cmap counts, features
per table, legacy kern, and the whole name table."""
import os
import sys

from fontTools.ttLib import TTFont

path = sys.argv[1]
f = TTFont(path)
print("size bytes", os.path.getsize(path))
print("glyphs", len(f.getGlyphOrder()), "codepoints", len(f.getBestCmap()))
for t in ("GSUB", "GPOS"):
    tags = sorted({r.FeatureTag for r in f[t].table.FeatureList.FeatureRecord}) if t in f else []
    print(t, tags)
print("legacy kern table", "kern" in f)
for r in f["name"].names:
    print(f"name {r.nameID} p{r.platformID} e{r.platEncID} l{r.langID:#x}: {r.toUnicode()}")
```

## Result

`merge.py` log (subset paths shortened to file names):

```text
Excalifont-Regular-3f2c5db56cc93c5a6873b1361d730c16.woff2 glyphs 19 features ['mark', 'mkmk']
Excalifont-Regular-41b173a47b57366892116a575a43e2b6.woff2 glyphs 74 features ['kern']
Excalifont-Regular-349fac6ca4700ffec595a7150a0d1e1d.woff2 glyphs 17 features ['kern']
Excalifont-Regular-623ccf21b21ef6b3a0d87738f77eb071.woff2 glyphs 4 features ['mkmk']
Excalifont-Regular-a88b72a24fb54c9f94e3b5fdaa7481c9.woff2 glyphs 217 features ['kern', 'liga', 'locl', 'mark', 'mkmk', 'ordn', 'zero']
Excalifont-Regular-b9dcf9d2e50a1eaf42fc664b50a3fd0d.woff2 glyphs 101 features ['kern', 'locl']
Excalifont-Regular-be310b9bcd4f1a43f571c46df7809174.woff2 glyphs 141 features ['kern', 'locl']
merged features ['kern', 'liga', 'locl', 'mark', 'mkmk', 'ordn', 'zero']
wrote PlacematHand-Regular.ttf
```

`check.py` output:

```text
size bytes 151992
glyphs 566 codepoints 561
GSUB ['locl', 'ordn', 'zero']
GPOS ['mark', 'mkmk']
legacy kern table False
name 0 p3 e1 l0x409: Copyright (c) 2024 by Excalidraw. All rights reserved.
name 1 p3 e1 l0x409: Placemat Hand
name 2 p3 e1 l0x409: Regular
name 3 p3 e1 l0x409: 1.000;DSGN;PlacematHand
name 4 p3 e1 l0x409: Placemat Hand Regular
name 5 p3 e1 l0x409: Version 1.000;Glyphs 3.2 (3227)
name 6 p3 e1 l0x409: PlacematHand-Regular
name 10 p3 e1 l0x409: Placemat Hand is a Modified Version of Excalifont under the SIL Open Font License 1.1: Excalidraw's seven web subsets merged into one font, with kerning and ligatures removed. Excalifont is by the Excalidraw authors; it succeeds Virgil, by Ellinor Rapp.
```

A rebuild with the same inputs and tools differs only in the `head` table's created and
modified timestamps, which the merger sets to the build time; every other table is identical.
The bytes in this directory are the ones recorded here:

Result SHA-256: e483262ebbe2a18e842dab7ebe252fd77c7ae854f63e7e9a46e4b09a5be1a169
