"""Bake a small ASCII atlas for file names and changing playback status."""
from PIL import Image, ImageDraw, ImageFont
font = ImageFont.truetype("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf", 34)
widths = [round(font.getlength(chr(i))) for i in range(32, 127)]
atlas = Image.new("L", (40, 44*len(widths)))
draw = ImageDraw.Draw(atlas)
for i in range(len(widths)):
    draw.text((0,44*i),chr(i+32),font=font,fill=255)
with open("target/atlas.h","w") as out:
    for name,data in [("widths", widths),("atlas", atlas.tobytes())]:
        out.write("static const unsigned char "+name+"[]={"+",".join(map(str,data))+"};\n")
