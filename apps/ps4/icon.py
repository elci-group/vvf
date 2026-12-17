from PIL import Image, ImageDraw
im = Image.new("RGB", (512,512))
draw = ImageDraw.Draw(im)
for y in range(512):
    draw.line((0,y,511,y), fill=(12+y//18,22+y//20,48+y//10))
for x in (52,196):
    draw.polygon([(x,190),(x+33,190),(x+67,280),(x+101,190),
                  (x+134,190),(x+82,322),(x+52,322)], fill="#f2fbff")
draw.polygon([(344,190),(458,190),(458,219),(377,219),(377,244),
              (442,244),(442,273),(377,273),(377,322),(344,322)], fill="#51ffcf")
im.save("sce_sys/icon0.png")
