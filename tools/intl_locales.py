#!/usr/bin/env python3
"""Writes the locale data of `Intl`, crates/lode-js/src/dom/web/intl/locales.bin, from CLDR.

Usage: python3 tools/intl_locales.py DIR

DIR holds the unpacked npm packages cldr-core, cldr-numbers-full, cldr-dates-full,
cldr-localenames-full, cldr-misc-full and cldr-units-full of one CLDR version (now 48.2.0), each in a
directory with its name less the `cldr-` prefix (Unicode-3.0 license). The output is an index,
one line per language: `language offset length tags...`, an empty line, and one raw deflate
stream per language. A stream is text: `@tag parent` starts a locale, `key<TAB>value` sets an
entry and `key` alone removes one its parent has. The first letters of a key say what it is: `n` and `N` numbers
(the locale's own digits and Latin ones), `c` currencies, `d` dates, `r` relative times, `l` lists,
`u` units, `x` names, `z` time zones, `p`, `o` and `q` plural rules.
"""
import json
import pathlib
import re
import sys
import zlib

ROOT = pathlib.Path(sys.argv[1])
OUT = pathlib.Path(__file__).resolve().parent.parent / "crates/lode-js/src/dom/web/intl/locales.bin"
SEP = "\x1f"
WIDTHS = {"wide": "w", "abbreviated": "a", "narrow": "n", "short": "s"}
# The simple units ECMA-402 lets a page name, and the compounds CLDR has a pattern for.
UNITS = """acre bit byte celsius centimeter day degree fahrenheit fluid-ounce foot gallon gigabit
gigabyte gram hectare hour inch kilobit kilobyte kilogram kilometer liter megabit megabyte meter
microsecond mile mile-scandinavian milliliter millimeter millisecond minute month nanosecond ounce
percent petabyte pound second stone terabit terabyte week yard year
kilometer-per-hour meter-per-second mile-per-hour mile-per-gallon""".split()
# Currencies whose names are kept. Symbols are kept for every currency that has one.
NAMED = """USD EUR GBP JPY CNY INR CAD AUD NZD CHF SEK NOK DKK ISK PLN CZK HUF RON BGN TRY RUB UAH
BRL MXN ARS CLP COP PEN ZAR EGP NGN KES MAD ILS SAR AED QAR KWD KRW TWD HKD SGD MYR THB IDR PHP VND
PKR BDT LKR RSD GEL KZT XAF XOF BTC""".split()
INTERVALS = (
    "y yM yMd yMEd yMMM yMMMd yMMMEd yMMMM yMMMMd yMMMMEd M Md MEd MMM MMMd MMMEd MMMM MMMMd MMMMEd "
    "d h H hm Hm"
).split()


def load(*path):
    with open(ROOT.joinpath(*path), encoding="utf-8") as f:
        return json.load(f)


def supplemental(name, key):
    return load("core/supplemental", name + ".json")["supplemental"][key]


def main_file(package, tag, name):
    """The locale's file, or its parent's where a package leaves the locale out."""
    while not (ROOT / package / "main" / tag / (name + ".json")).exists():
        up = PARENTS.get(tag) or tag.rpartition("-")[0]
        if not up:
            raise SystemExit(f"{package} has no {name}.json for {tag}")
        tag = up
    return load(package, "main", tag, name + ".json")["main"][tag]


PARENTS = supplemental("parentLocales", "parentLocales")["parentLocale"]
LIKELY = supplemental("likelySubtags", "likelySubtags")
DIGITS = {
    k: v["_digits"]
    for k, v in supplemental("numberingSystems", "numberingSystems").items()
    if "_digits" in v
}


def maximized(tag):
    parts = tag.split("-")
    lang = parts[0]
    script = next((p for p in parts[1:] if len(p) == 4 and p.isalpha()), None)
    region = next((p for p in parts[1:] if len(p) in (2, 3) and p != lang), None)
    for key in ("-".join(filter(None, k)) for k in ((lang, script, region), (lang, region), (lang, script), (lang,))):
        if key in LIKELY:
            full = LIKELY[key].split("-")
            return lang, script or full[1], region or full[2]
    return lang, script, region


def numbers(tag, d):
    data = main_file("numbers-full", tag, "numbers")["numbers"]
    default = data["defaultNumberingSystem"]
    if default not in DIGITS:
        default = "latn"
    d["ns"] = default
    d["nG"] = data["minimumGroupingDigits"]
    for system, p in ((default, "n"), *((("latn", "N"),) if default != "latn" else ())):
        end = "-numberSystem-" + system
        if "symbols" + end not in data:
            continue
        s = data["symbols" + end]
        for key, name in (
            ("d", "decimal"), ("g", "group"), ("m", "minusSign"), ("p", "plusSign"),
            ("c", "percentSign"), ("i", "infinity"), ("n", "nan"),
            ("e", "exponential"), ("x", "approximatelySign"),
        ):
            d[p + "." + key] = s[name]
        if "currencyDecimal" in s:
            d[p + ".cd"] = s["currencyDecimal"]
        if "currencyGroup" in s:
            d[p + ".cg"] = s["currencyGroup"]
        decimal = data["decimalFormats" + end]
        money = data["currencyFormats" + end]
        d[p + ".P"] = decimal["standard"]
        d[p + ".Q"] = data["percentFormats" + end]["standard"]
        for key, name in (("C", "standard"), ("A", "accounting")):
            d[p + "." + key] = money[name]
            d[p + "." + key + "a"] = money.get(name + "-alphaNextToNumber", money[name])
        for key, value in money.items():
            if key.startswith("unitPattern-count-"):
                d[p + ".u." + key[18:]] = value
        d[p + ".r"] = data["miscPatterns" + end]["range"]
        for key, table in (
            ("s", decimal["short"]["decimalFormat"]),
            ("l", decimal["long"]["decimalFormat"]),
            ("m", money.get("short", {}).get("standard", {})),
        ):
            for name, value in table.items():
                m = re.fullmatch(r"1(0+)-count-(\w+)(-alphaNextToNumber)?", name)
                if m:
                    alpha = "a" if m[3] else ""
                    d[f"{p}.{key}{alpha}.{len(m[1])}.{m[2]}"] = value


def currencies(tag, d):
    table = main_file("numbers-full", tag, "currencies")["numbers"]["currencies"]
    for code, c in table.items():
        if not re.fullmatch("[A-Z]{3}", code):
            continue
        symbol = c.get("symbol", code)
        if symbol != code:
            d["c." + code] = symbol
        narrow = c.get("symbol-alt-narrow", symbol)
        if narrow != symbol:
            d["cn." + code] = narrow
        if code in NAMED and "displayName" in c:
            d["cd." + code] = c["displayName"]
            for key, value in c.items():
                if key.startswith("displayName-count-"):
                    d["cd." + code + "." + key[18:]] = value


def dates(tag, d):
    g = main_file("dates-full", tag, "ca-gregorian")["dates"]["calendars"]["gregorian"]
    order = "sun mon tue wed thu fri sat".split()
    for form, f in (("format", "f"), ("stand-alone", "s")):
        for width, w in WIDTHS.items():
            if width in g["months"][form]:
                m = g["months"][form][width]
                d[f"dM.{f}.{w}"] = SEP.join(m[str(i)] for i in range(1, 13))
            if width in g["days"][form]:
                m = g["days"][form][width]
                d[f"dE.{f}.{w}"] = SEP.join(m[i] for i in order)
    for width in ("wide", "abbreviated", "narrow"):
        p = g["dayPeriods"]["format"][width]
        d["da." + WIDTHS[width]] = p["am"] + SEP + p["pm"]
        for name, value in p.items():
            if name not in ("am", "pm") and "-alt-" not in name:
                d[f"dB.{WIDTHS[width]}.{name}"] = value
    for name, w in (("eraNames", "w"), ("eraAbbr", "a"), ("eraNarrow", "n")):
        d["dG." + w] = g["eras"][name]["0"] + SEP + g["eras"][name]["1"]
    pattern = lambda v: v if isinstance(v, str) else v["_value"]
    joined = g["dateTimeFormats"]
    at = g["dateTimeFormats-atTime"]["standard"]
    for style in ("full", "long", "medium", "short"):
        d["df." + style] = pattern(g["dateFormats"][style])
        d["dt." + style] = pattern(g["timeFormats"][style])
        d["dd." + style] = pattern(joined[style])
        d["dD." + style] = pattern(at[style])
    for key, value in joined["availableFormats"].items():
        if re.fullmatch("[GyMEdHhmsv]+", key) or re.fullmatch("E?Bhm?s?", key):
            d["ds." + key] = value
    d["dz"] = joined["appendItems"]["Timezone"]
    d["de"] = joined["appendItems"]["Era"]
    d["dI"] = joined["intervalFormats"]["intervalFormatFallback"]
    for key in INTERVALS:
        for field, value in joined["intervalFormats"].get(key, {}).items():
            if "-alt-" not in field:
                d[f"di.{key}.{field}"] = value
    rules = DAY_PERIODS.get(tag) or DAY_PERIODS.get(tag.split("-")[0]) or {}
    minutes = lambda s: str(int(s[:2]) * 60 + int(s[3:]))
    d["dP"] = " ".join(
        f"{name} {minutes(r['_from'])} {minutes(r['_before'])}" for name, r in sorted(rules.items()) if "_from" in r
    )
    region = maximized(tag)[2]
    hours = supplemental_time.get(tag) or supplemental_time.get(region) or supplemental_time["001"]
    d["dh"] = hours["_preferred"][0]
    d["dH"] = " ".join(h for h in hours["_allowed"].split() if h in ("h", "H", "K", "k"))


DAY_PERIODS = supplemental("dayPeriods", "dayPeriodRuleSet")
supplemental_time = supplemental("timeData", "timeData")


def fields(tag, d):
    table = main_file("dates-full", tag, "dateFields")["dates"]["fields"]
    for unit in "second minute hour day week month quarter year".split():
        for width, w in (("", "l"), ("-short", "s"), ("-narrow", "n")):
            f = table[unit + width]
            for key, value in f.items():
                if key.startswith("relative-type-"):
                    d[f"r.{unit}.{w}.{key[14:]}"] = value
                elif key.startswith("relativeTime-type-"):
                    for count, text in value.items():
                        if count.startswith("relativeTimePattern-count-"):
                            d[f"r.{unit}.{w}.{key[18]}.{count[26:]}"] = text


def lists(tag, d):
    table = main_file("misc-full", tag, "listPatterns")["listPatterns"]
    for kind, k in (("standard", "c"), ("or", "d"), ("unit", "u")):
        for width, w in (("", "l"), ("-short", "s"), ("-narrow", "n")):
            p = table[f"listPattern-type-{kind}{width}"]
            d[f"l.{k}.{w}"] = SEP.join(p[x] for x in ("start", "middle", "end", "2"))


def units(tag, d):
    table = main_file("units-full", tag, "units")["units"]
    for width, w in (("long", "l"), ("short", "s"), ("narrow", "n")):
        d["u.per." + w] = table[width]["per"]["compoundUnitPattern"]
        for name in UNITS:
            u = next(v for k, v in table[width].items() if k.split("-", 1)[1:] == [name])
            for key, value in u.items():
                if re.fullmatch("unitPattern-count-[a-z]+", key):
                    d[f"u.{name}.{w}.{key[18:]}"] = value
            if "perUnitPattern" in u:
                d[f"u.{name}.{w}.per"] = u["perUnitPattern"]


# CLDR's names for the fields of a date, and ECMA-402's.
FIELD_NAMES = {
    "era": "era", "year": "year", "quarter": "quarter", "month": "month", "week": "weekOfYear",
    "weekday": "weekday", "day": "day", "dayperiod": "dayPeriod", "hour": "hour",
    "minute": "minute", "second": "second", "zone": "timeZoneName",
}


def names(tag, d):
    base = "localenames-full"
    regions = main_file(base, tag, "territories")["localeDisplayNames"]["territories"]
    for key, value in regions.items():
        if re.fullmatch("[A-Z]{2}|001|150|419", key):
            if value != key:
                d["xr." + key] = value
            short = regions.get(key + "-alt-short")
            if short:
                d["xR." + key] = short
    languages = main_file(base, tag, "languages")["localeDisplayNames"]["languages"]
    for key, value in languages.items():
        if "-alt-" not in key and (key in LANGUAGES or "-" in key) and value != key:
            d["xl." + key] = value
    scripts = main_file(base, tag, "scripts")["localeDisplayNames"]["scripts"]
    for key in SCRIPTS:
        if scripts.get(key, key) != key:
            d["xs." + key] = scripts[key]
    types = main_file(base, tag, "localeDisplayNames")["localeDisplayNames"]["types"]
    if "gregorian" in types.get("calendar", {}):
        d["xc.gregory"] = types["calendar"]["gregorian"]
    fields = main_file("dates-full", tag, "dateFields")["dates"]["fields"]
    for name, code in FIELD_NAMES.items():
        for width, w in (("", "l"), ("-short", "s"), ("-narrow", "n")):
            value = fields.get(name + width, {}).get("displayName")
            if value:
                d[f"xf.{code}.{w}"] = value
    p = main_file(base, tag, "localeDisplayNames")["localeDisplayNames"]["localeDisplayPattern"]
    d["xp"] = p["localePattern"]
    d["xS"] = p["localeSeparator"]


def zones(tag, d):
    z = main_file("dates-full", tag, "timeZoneNames")["dates"]["timeZoneNames"]
    d["zg"], d["zh"], d["z0"] = z["gmtFormat"], z["hourFormat"], z["gmtZeroFormat"]
    utc = z["zone"].get("Etc", {}).get("UTC", {})
    for width, w in (("long", "l"), ("short", "s")):
        if "standard" in utc.get(width, {}):
            d["zu." + w] = utc[width]["standard"]
    for name, m in z.get("metazone", {}).items():
        if name not in METAZONES:
            continue
        for width, w in (("long", "l"), ("short", "s")):
            for kind, value in m.get(width, {}).items():
                if value != "∅∅∅":
                    d[f"zm.{name}.{w}.{kind[0]}"] = value


def plural_rules(tag, d):
    lang = tag.split("-")[0]
    for name, p in (("plurals", "p"), ("ordinals", "o")):
        kind = "cardinal" if p == "p" else "ordinal"
        table = supplemental(name, "plurals-type-" + kind)
        rules = table.get(tag) or table.get(lang) or {}
        for key, value in rules.items():
            rule = value.split("@")[0].strip()
            if rule:
                d[f"{p}.{key[17:]}"] = re.sub(r"\s*(,|\.\.|%|!=|=)\s*", r"\1", rule)
    ranges = supplemental("pluralRanges", "plurals").get(lang, {})
    for key, value in ranges.items():
        m = re.fullmatch(r"pluralRange-start-(\w+)-end-(\w+)", key)
        if m:
            d[f"q.{m[1]}.{m[2]}"] = value


def entries(tag):
    d = {}
    for part in (numbers, currencies, dates, fields, lists, units, names, zones, plural_rules):
        part(tag, d)
    for key, value in d.items():
        assert "\t" not in value and "\n" not in value, (tag, key)
    return d


def common():
    """What no language owns: digits, currency digits, metazones, weeks and likely subtags."""
    d = {"D." + k: v for k, v in DIGITS.items() if len(v) == 10 or k in ("mathsans",)}
    for code, value in supplemental("currencyData", "currencyData")["fractions"].items():
        if value["_digits"] != "2" and code != "DEFAULT":
            d["f." + code] = value["_digits"]
    d["V.numberingSystem"] = " ".join(sorted(k[2:] for k in d if k.startswith("D.")))
    money = main_file("numbers-full", "en", "currencies")["numbers"]["currencies"]
    d["V.currency"] = " ".join(sorted(money))
    d["V.unit"] = " ".join(sorted(u for u in UNITS if "-per-" not in u))
    info = supplemental("metaZones", "metaZones")["metazoneInfo"]["timezone"]

    def walk(node, path):
        if isinstance(node, list):
            meta = node[-1]["usesMetazone"]
            if "_to" not in meta:
                d["Z." + "/".join(path)] = meta["_mzone"]
        else:
            for key, value in node.items():
                walk(value, path + [key])

    walk(info, [])
    week = supplemental("weekData", "weekData")
    for name, key in (("firstDay", "wf"), ("weekendStart", "ws"), ("weekendEnd", "we"), ("minDays", "wm")):
        for region, value in week[name].items():
            if "-alt-" not in region:
                d[f"{key}.{region}"] = value
    for key, value in LIKELY.items():
        if key.split("-")[0] in LANGUAGES or key.startswith("und"):
            d["L." + key] = value
    return d


levels = load("core/coverageLevels.json")["effectiveCoverageLevels"]
tags = [t for t, level in levels.items() if level == "modern" and t != "und" and (ROOT / "numbers-full/main" / t).exists()]
LANGUAGES = {t.split("-")[0] for t in tags} | set(
    "aa ab ace ain am an ang arc ase av ay bem bi bm bo br ce ch co cr csb ckb cu cop dv dz ee egy"
    " eo es ff fj fo fur fy gaa gn got grc gsw gv haw ho iu kab kg ki kj kl kr ks ku kv kw la lb"
    " lg li ln lu mai mg mh mi moh mt na nap nd ng nv ny oc oj om os pap pi prg qu rn root rw sa sc"
    " scn sco se sg sm smn sn ss st su szl tg tl tlh tn to ts tt tw ty tzm ug ve vec vo wa wo xh yi za".split()
)
SCRIPTS = "Arab Armn Beng Cyrl Deva Ethi Geor Grek Gujr Guru Hang Hani Hans Hant Hebr Hira Jpan Kana Khmr Knda Kore Laoo Latn Mlym Mong Mymr Orya Sinh Taml Telu Thaa Thai Tibt".split()
METAZONES = set()


def main():
    root = common()
    METAZONES.update(v for k, v in root.items() if k.startswith("Z."))
    data = {tag: entries(tag) for tag in tags}
    known = set(tags)
    parent = {}
    for tag in tags:
        up = PARENTS.get(tag) or (tag.rsplit("-", 1)[0] if "-" in tag else None)
        while up and up not in known:
            up = PARENTS.get(up) or (up.rsplit("-", 1)[0] if "-" in up else None)
        parent[tag] = up if up in known else None
    # Tags ICU also lists: the default region of a language, and a region without its script.
    extra = {}
    for tag in load("core/defaultContent.json")["defaultContent"]:
        up = tag.rsplit("-", 1)[0]
        while up not in known and "-" in up:
            up = up.rsplit("-", 1)[0]
        if up in known and tag not in known:
            extra[tag] = up
    for tag in list(known) + list(extra):
        parts = tag.split("-")
        if len(parts) == 3 and len(parts[1]) == 4:
            short = parts[0] + "-" + parts[2]
            if short not in known and maximized(short)[1] == parts[1]:
                extra[short] = tag
    for tag, up in extra.items():
        data[tag], parent[tag] = data.get(up) or data[extra[up]], up
    groups = {"und": ["@und -\n" + "".join(f"{k}\t{v}\n" for k, v in sorted(root.items()))]}
    listed = {"und": []}
    # The parent first, so that a reader can stop at the locale it wants.
    depth = lambda t: 0 if parent[t] is None else 1 + depth(parent[t])
    for tag in sorted(data, key=lambda t: (depth(t), t)):
        up = parent[tag]
        above = data[up] if up else {}
        lines = [f"@{tag} {up or '-'}\n"]
        lines += [f"{k}\t{v}\n" for k, v in sorted(data[tag].items()) if above.get(k) != v]
        lines += [f"{k}\n" for k in sorted(above) if k not in data[tag]]
        lang = tag.split("-")[0]
        groups.setdefault(lang, []).append("".join(lines))
        listed.setdefault(lang, []).append(tag)
    index, blob, plain = [], b"", 0
    for lang in sorted(groups):
        text = "".join(groups[lang]).encode()
        plain += len(text)
        z = zlib.compressobj(9, zlib.DEFLATED, -15)
        packed = z.compress(text) + z.flush()
        index.append(f"{lang} {len(blob)} {len(packed)} {' '.join(sorted(listed[lang]))}".rstrip() + "\n")
        blob += packed
    OUT.write_bytes("".join(index).encode() + b"\n" + blob)
    print(f"{len(data)} locales in {len(groups)} groups, {plain} bytes of text, {OUT.stat().st_size} bytes")


main()
