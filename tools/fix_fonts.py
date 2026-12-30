"""Делает русские начертания и табличные цифры основными.

Sofia Sans по умолчанию рисует болгарскую кириллицу, а egui не умеет включать locl/tnum.
Запуск: pip install fonttools && python tools/fix_fonts.py assets/fonts/*.ttf
"""
import sys
from fontTools.ttLib import TTFont

for path in sys.argv[1:]:
    font = TTFont(path)
    glyphs = set(font.getGlyphOrder())
    n = 0
    for table in font["cmap"].tables:
        for code, name in list(table.cmap.items()):
            # Крупным узким цифрам одинаковая ширина только вредит.
            for suffix in (".loclRUS",) if "XCond" in path else (".loclRUS", ".tf"):
                if name + suffix in glyphs:
                    table.cmap[code] = name + suffix
                    n += 1
    font.save(path)
    print(path, n)
