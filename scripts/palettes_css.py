"""H1: AURION CSS variables for the eight suite palettes, from Aeterna's palettes.json.

Translucent surfaces are blended over the palette's backdrop so AURION's solid screens keep
their structure. Prints a contrast report and writes the CSS block to argv[2].
"""
import json
import re
import sys

palettes = json.load(open(sys.argv[1]))


def rgba(text):
    text = text.strip()
    if text.startswith("#"):
        return tuple(int(text[i:i + 2], 16) for i in (1, 3, 5)) + (1.0,)
    parts = re.findall(r"[\d.]+", text)
    return (int(parts[0]), int(parts[1]), int(parts[2]), float(parts[3]) if len(parts) > 3 else 1.0)


def blend(top, under):
    t, u = rgba(top), rgba(under)
    a = t[3]
    return "#" + "".join(f"{round(t[i] * a + u[i] * (1 - a)):02x}" for i in range(3))


def luminance(hex_):
    def channel(c):
        c = c / 255
        return c / 12.92 if c <= 0.04045 else ((c + 0.055) / 1.055) ** 2.4
    r, g, b, _ = rgba(hex_)
    return 0.2126 * channel(r) + 0.7152 * channel(g) + 0.0722 * channel(b)


def contrast(a, b):
    la, lb = sorted((luminance(a), luminance(b)), reverse=True)
    return (la + 0.05) / (lb + 0.05)


CHOICES = []


def readable(candidates, surface):
    """The first source colour that reads at 4.5:1 or more on the surface."""
    for name, value in candidates:
        if contrast(value, surface) >= 4.5:
            CHOICES.append(name)
            return value
    CHOICES.append("none")
    return candidates[0][1]


def tokens(mode):
    canvas = blend(mode["backdropVia"], "#000000")
    surface = blend(mode["surface"], canvas)
    muted = readable([("textFaint", mode["textFaint"]), ("textMuted", mode["textMuted"])], surface)
    accent = readable([(key, mode[key]) for key in ("accent", "focus", "accentGradientTo", "accent2")], surface)
    return {
        "--canvas": canvas,
        "--surface": surface,
        "--raised": blend(mode["surfaceRaised"], canvas),
        "--sunken": blend(mode["surfaceSunken"], surface),
        "--border": blend(mode["border"], surface),
        "--border-strong": blend(mode["borderStrong"], surface),
        "--text": mode["text"],
        "--text-secondary": mode["textMuted"],
        "--text-muted": muted,
        "--accent": accent,
        "--accent-fill": mode["accent"],
        "--accent-ink": mode["accentFg"],
        "--accent-tint": blend(mode["accentSoft"], surface),
        "--positive": mode["success"],
        "--positive-tint": blend(mode["successSoft"], surface),
        "--caution": mode["warning"],
        "--caution-tint": blend(mode["warningSoft"], surface),
        "--negative": mode["danger"],
        "--negative-tint": blend(mode["dangerSoft"], surface),
        "--track": blend(mode["surfaceSunken"], surface),
        "--proposal-border": blend(mode["borderStrong"], blend(mode["accentSoft"], surface)),
        "--focus": mode["focus"],
        "--overlay-shadow": f"0 8px 24px {mode['shadow']}",
    }


def block(selector, values, indent="  "):
    body = "\n".join(f"{indent}  {key}: {value};" for key, value in values.items())
    return f"{indent}{selector} {{\n{body}\n{indent}}}"


report, css = [], []
header = [
    "/* H1: the eight suite palettes (plan section 35), from Aeterna CRM docs/design/palettes.json.",
    "   Translucent surfaces are blended over each palette's backdrop, so screens keep their structure",
    "   and change colour only. AURION's muted text and accent text take the first source colour that",
    "   reads at 4.5:1 on the surface. No palette chosen keeps AURION's own teal. Generated; edit the",
    "   source values, not these lines. */",
]
css.append("\n".join(header))
for palette in palettes:
    pid = palette["id"]
    day, night = tokens(palette["day"]), tokens(palette["night"])
    for mode_name, values in (("day", day), ("night", night)):
        surface = values["--surface"]
        row = {
            "text": contrast(values["--text"], surface),
            "muted": contrast(values["--text-secondary"], surface),
            "faint": contrast(values["--text-muted"], surface),
            "accent_ink": contrast(values["--accent-ink"], values["--accent-fill"]),
            "accent_on_surface": contrast(values["--accent"], surface),
        }
        ok = row["text"] >= 7 and row["muted"] >= 4.5 and row["faint"] >= 4.5 and row["accent_ink"] >= 4.5 and row["accent_on_surface"] >= 4.5
        report.append(f"{pid:10} {mode_name:5} " + " ".join(f"{k}={v:.2f}" for k, v in row.items()) + ("" if ok else "  BELOW"))
    css.append(block(f':root[data-palette="{pid}"]', day, ""))
    css.append(block(f':root[data-palette="{pid}"][data-theme="dark"]', night, ""))
    css.append("@media (prefers-color-scheme: dark) {\n" + block(f':root[data-palette="{pid}"]:not([data-theme="light"])', night) + "\n}")
open(sys.argv[2], "w").write("\n\n".join(css) + "\n")
print("\n".join(report))
print("choices:", CHOICES)
print("names:", [(p["id"], p["name"]) for p in palettes])
