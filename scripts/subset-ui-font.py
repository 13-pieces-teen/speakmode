"""Rebuild the optional fast path for interface text from the bundled font.

Run manually with Python, fonttools 4.51.0 and brotli 1.0.9. The application
build uses the checked-in result and always retains the original full font.
"""
from pathlib import Path
from hashlib import sha256
from fontTools import subset
from fontTools.ttLib import TTFont

APP = Path(__file__).resolve().parents[1] / "app"
FONTS = APP / "public" / "fonts"
SOURCE = FONTS / "SourceHanSansCN-VF.woff2"
OUTPUT = FONTS / "SpeakModeUI-VF.woff2"


def build():
    if sha256(SOURCE.read_bytes()).hexdigest() != "f971e3bff46f76b49e1d5510556c2297c618ec4b491a295a4e741cdd38257799":
        raise ValueError("Check source font version, name records and notices before regenerating")
    points = set(range(32, 127))
    for path in (APP / "src").rglob("*"):
        if path.suffix in {".ts", ".tsx", ".css"}:
            points.update(map(ord, path.read_text(encoding="utf-8")))
    # Keep common typography used in formatted dates, durations and numbers.
    points.update(map(ord, "年月日时分秒周一二三四五六七八九十百千万零今天昨天更早的口述…—·–‘’“”￥，。！？：、（）"))
    font = TTFont(SOURCE, recalcTimestamp=False)
    options = subset.Options()
    options.name_IDs = ["*"]
    options.name_languages = ["*"]
    options.layout_features = ["*"]
    builder = subset.Subsetter(options=options)
    builder.populate(unicodes=points)
    builder.subset(font)
    # Rename the derivative, including its named variable instances. Keep
    # original copyright, attribution, trademark and license records intact.
    for record in font["name"].names:
        if record.nameID in {1, 4, 16}:
            record.string = "SpeakMode UI".encode(record.getEncoding())
        elif record.nameID in {3, 6} or record.nameID >= 265:
            value = record.toUnicode().replace("SourceHanSansCNVF", "SpeakModeUI")
            record.string = value.encode(record.getEncoding())
    font.flavor = "woff2"
    font.save(OUTPUT)
    print(f"{OUTPUT.name}  {len(font.getBestCmap())} code points  {OUTPUT.stat().st_size} bytes")


if __name__ == "__main__":
    build()
