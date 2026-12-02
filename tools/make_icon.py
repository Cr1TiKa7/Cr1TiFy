"""Draws assets/icon.png and assets/icon.ico (run with Python and Pillow)."""
import math
from PIL import Image, ImageDraw

SIZE = 1024
SCALE = 4  # supersampling
BLUE = (30, 144, 255, 255)  # dodgerblue, the default accent
WHITE = (255, 255, 255, 255)


def draw(size=SIZE):
    n = size * SCALE
    img = Image.new("RGBA", (n, n), (0, 0, 0, 0))
    d = ImageDraw.Draw(img)
    d.rounded_rectangle((0, 0, n - 1, n - 1), radius=int(n * 0.225), fill=BLUE)

    # The mark lives in a 100 x 100 box. It is enlarged a little around the center.
    zoom = 1.18
    k = n / 100.0

    def p(x, y):
        return ((50 + (x - 50) * zoom) * k, (50 + (y - 50) * zoom) * k)

    def dot(x, y, r):
        cx, cy = p(x, y)
        rr = r * zoom * k
        d.ellipse((cx - rr, cy - rr, cx + rr, cy + rr), fill=WHITE)

    # The arc: center (50, 50), radius 32, from the upper right the long way round to the
    # lower right. Stroke 12 with round caps.
    start = math.atan2(29.4 - 50, 74.5 - 50)
    end = math.atan2(70.6 - 50, 74.5 - 50)
    sweep = (start - end) % (2 * math.pi)  # counterclockwise on screen
    steps = 400
    pts = []
    for i in range(steps + 1):
        a = start - sweep * i / steps
        pts.append((50 + 32 * math.cos(a), 50 + 32 * math.sin(a)))
    for x, y in pts:
        dot(x, y, 6)

    # The play triangle: filled, with a round 5 wide outline.
    tri = [(43, 37), (43, 63), (64, 50)]
    d.polygon([p(*t) for t in tri], fill=WHITE)
    for i in range(3):
        a, b = tri[i], tri[(i + 1) % 3]
        for j in range(60):
            t = j / 59
            dot(a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, 2.5)
    return img.resize((size, size), Image.LANCZOS)


if __name__ == "__main__":
    big = draw()
    big.resize((256, 256), Image.LANCZOS).save("assets/icon.png")
    sizes = [16, 24, 32, 48, 64, 128, 256]
    big.save("assets/icon.ico", sizes=[(s, s) for s in sizes])
    print("wrote assets/icon.png and assets/icon.ico")
