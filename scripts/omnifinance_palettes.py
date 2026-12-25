"""H1: the five suite palettes as source JSON for palettes_css.py, from OmniFinance's colour values.

The owner chose OmniFinance's look as the suite default (2026-12-25). Only colour values are taken;
no OmniFinance code. Writes JSON in the shape palettes_css.py reads to argv[1].
"""
import json
import sys

# id, name, a1 (deep), a2 (accent), a3 (light)
THEMES = [
    ("burgundy", "Burgundy", "#6b1230", "#b0203f", "#e3a58f"),
    ("sapphire", "Sapphire", "#1b3478", "#2563eb", "#6ea8ff"),
    ("emerald", "Emerald & Gold", "#0b4f3a", "#0b8460", "#d6b04a"),
    ("graphite", "Graphite & Copper", "#3b3a3d", "#c2541c", "#f0bf8c"),
    ("indigo", "Indigo", "#312a9c", "#5b5bf0", "#a7b0ff"),
]


def rgb(hex_):
    return [int(hex_[i:i + 2], 16) for i in (1, 3, 5)]


def mix(a, share, b):
    """CSS color-mix in srgb: `share` of a, the rest b."""
    return "#" + "".join(f"{round(x * share + y * (1 - share)):02x}" for x, y in zip(rgb(a), rgb(b)))


def alpha(hex_, a):
    r, g, b = rgb(hex_)
    return f"rgba({r},{g},{b},{a})"


def palette(pid, name, a1, a2, a3):
    day = {
        "backdropVia": "#eef0f4", "surface": "#ffffff", "surfaceRaised": "#ffffff", "surfaceSunken": "#f1f2f5",
        "border": "rgba(30,15,25,.08)", "borderStrong": "rgba(30,15,25,.14)",
        "text": "#1d1519", "textMuted": "#6a6066", "textFaint": "#7b7378",
        "accent": a2, "focus": a2, "accentGradientTo": a1, "accent2": a1, "accentFg": "#ffffff",
        "accentSoft": alpha(a2, 0.12),
        "success": "#177a48", "successSoft": "rgba(29,138,82,.10)",
        "warning": "#9a5c00", "warningSoft": "rgba(214,140,20,.13)",
        "danger": "#c0283c", "dangerSoft": "rgba(192,40,60,.10)",
        "shadow": "rgba(40,10,30,.28)",
    }
    night = {
        "backdropVia": mix(a1, 0.18, "#08060a"), "surface": "#1c141a",
        "surfaceRaised": "rgba(255,255,255,.045)", "surfaceSunken": "rgba(0,0,0,.28)",
        "border": "rgba(255,255,255,.08)", "borderStrong": "rgba(255,255,255,.16)",
        "text": "#f4eef1", "textMuted": "#b9adb4", "textFaint": "#8a7f86",
        "accent": a2, "focus": mix(a2, 0.7, a3), "accentGradientTo": a3, "accent2": a3, "accentFg": "#ffffff",
        "accentSoft": alpha(a2, 0.20),
        "success": "#3ccf8e", "successSoft": "rgba(60,207,142,.12)",
        "warning": "#f2b84b", "warningSoft": "rgba(242,184,75,.13)",
        "danger": "#ff6b7f", "dangerSoft": "rgba(255,107,127,.12)",
        "shadow": "rgba(0,0,0,.65)",
    }
    return {"id": pid, "name": name, "day": day, "night": night}


json.dump([palette(*theme) for theme in THEMES], open(sys.argv[1], "w"), indent=2)
