"""Builds the rules of the `us-sales-tx` pack from the Texas Comptroller's quarterly rate file.

    python3 -I scripts/convert_tx_rates.py <taxrates.txt> <rules.json> <conversion-log.txt>

The rate file is read as data, by authority code (docs/research/US.md, decision D9): a row
is a listing of up to four authorities, not a stack. Every repaired defect and every row
left out is written to the log. The values that are not in the file (the state rate's
source, the cap, the single local rate, the due-date rule, the changes of 1 January 2027)
are typed here from the texts docs/research/US.md quotes.
"""

import datetime
import hashlib
import json
import re
import sys
from decimal import Decimal

FLOOR = "2026-10-01"
QUARTER = "20264"
KINDS = {"2": "city", "3": "transit", "4": "county", "5": "special_purpose_district", "6": "combined_area"}
COLUMN = {"2": 0, "6": 0, "4": 3, "5": 6, "3": 9, "1": 0}
# Rows of the file that name no taxing authority: aids of the Comptroller's filing software.
PSEUDO_NAMES = ("Error Tax", "Error SPD", "Unspecified", "Unspecified SPD")
CAP = Decimal("0.02")

# Federal Reserve K.8 holidays of 2026 and 2027 (docs/research/US.md, US-U06).
HOLIDAYS = [
    "2026-01-01", "2026-01-19", "2026-02-16", "2026-05-25", "2026-06-19", "2026-07-04", "2026-09-07",
    "2026-10-12", "2026-11-11", "2026-11-26", "2026-12-25",
    "2027-01-01", "2027-01-18", "2027-02-15", "2027-05-31", "2027-06-19", "2027-07-04", "2027-07-05",
    "2027-09-06", "2027-10-11", "2027-11-11", "2027-11-25", "2027-12-25",
]
# The due dates the Comptroller prints: 2026, and 20 January 2027 from the rate file.
PRINTED = [
    "2026-01-20", "2026-02-20", "2026-03-20", "2026-04-20", "2026-05-20", "2026-06-22", "2026-07-20",
    "2026-08-20", "2026-09-21", "2026-10-20", "2026-11-20", "2026-12-21", "2027-01-20",
]
# Local Sales Tax Rate Changes effective 1 January 2027 (Comptroller, quarterly-updates/jan-2027).
CHANGED_2027 = {"2061239": "0.02", "2079015": "0.0175"}
NEW_2027 = [
    ("5079809", "Rosenberg Crime Control and Prevention District", "0.0025"),
    ("5014530", "Little River Academy Municipal Development District", "0.0025"),
    ("6129612", "Crandall/Kaufman County Emergency Services District No. 7", "0.02"),
    ("6227114", "Lago Vista/Travis County Emergency Services District No. 1", "0.01"),
    ("6079658", "Needville/Fort Bend County Emergency Services District No. 9", "0.02"),
]
ABOLISHED_2027 = ["6079621"]

SRC_FILE = (
    "[01 §2.7 #52][research US RF-Q4] Texas Comptroller, sales tax rate file taxrates.txt of quarter "
    "20264 (as of 2026-10-01), read 2026-12-27: "
)
SRC_2027 = (
    "[01 §2.7 #51][research US CP-Q127] Texas Comptroller, Local Sales Tax Rate Changes effective "
    "January 1, 2027, read 2026-12-27: "
)


def due_date(year, month):
    """The 20th of the month after `month`, moved past Saturdays, Sundays and HOLIDAYS."""
    day = datetime.date(year + month // 12, month % 12 + 1, 20)
    while day.weekday() >= 5 or day.isoformat() in HOLIDAYS:
        day += datetime.timedelta(days=1)
    return day.isoformat()


def iso(text):
    month, day, year = text.split("/")
    return f"{int(year):04d}-{int(month):02d}-{int(day):02d}"


def version(number, valid_from, source, payload=None):
    made = {"version": number, "valid_from": valid_from}
    if payload is None:
        made["tombstone"] = True
    else:
        made["payload"] = payload
    made["source"] = source
    return made


def read_authorities(lines, log):
    """`{code: (name, rate)}` of the rate rows, with the defects repaired and logged."""
    found, names, spaces, left_out = {}, {}, 0, {}
    for number, line in enumerate(lines, 1):
        raw = line.split("\t")
        if len(raw) != 12:
            sys.exit(f"line {number}: {len(raw)} fields, not 12")
        fields = [field.strip() for field in raw]
        spaces += sum(1 for before, after in zip(raw, fields) if before != after)
        for at in (0, 3, 6, 9):
            name, code, rate = fields[at : at + 3]
            if code == "" and rate == "" and name == "n/a":
                log.append(f"line {number}: malformed row, the last code and rate are empty; read as n/a and 0: {raw!r}")
                code, rate = "n/a", "0"
            if code == "n/a":
                if rate != "0":
                    sys.exit(f"line {number}: no code but the rate {rate}")
                continue
            if not re.fullmatch(r"[0-9]{7}", code) or COLUMN.get(code[0]) != at:
                sys.exit(f"line {number}: the code {code!r} in column {at}")
            if not re.fullmatch(r"0\.[0-9]{1,5}", rate) or not Decimal(0) < Decimal(rate) <= CAP:
                sys.exit(f"line {number}: the rate {rate!r} of {code}")
            if code[0] == "1" or name in PSEUDO_NAMES:
                left_out[code] = (name, rate)
                continue
            if code in found and found[code][1] != rate:
                sys.exit(f"the code {code} carries two rates")
            found.setdefault(code, (name, rate))
            names.setdefault(code, []).append(name)
    log.append(f"{spaces} fields carried spaces at their ends; removed")
    for code in sorted(names):
        spellings = sorted(set(names[code]))
        if len(spellings) > 1:
            log.append(f"code {code} is spelled {spellings}; the first in file order is kept: {found[code][0]!r}")
    for code, (name, rate) in sorted(left_out.items()):
        why = "a special code, not a local authority" if code[0] == "1" else "names no taxing authority"
        log.append(f"left out: {code} {name!r} {rate} ({why})")
    return found


def main():
    source, rules_path, log_path = sys.argv[1:4]
    data = open(source, "rb").read()
    lines = [line.rstrip("\r") for line in data.decode("ascii").split("\n") if line.strip()]
    header = lines[0].split("\t")
    if header[1] != QUARTER or header[4] != "0.0625" or int(header[6]) != len(lines):
        sys.exit(f"an unexpected header: {header[:7]}")
    log = [
        f"source: taxrates.txt, quarter {QUARTER}, {len(data)} bytes, sha256 {hashlib.sha256(data).hexdigest()}",
        f"lines: {len(lines)} (1 header, 16 due-date rows, {len(lines) - 17} rate rows)",
    ]
    # The due-date rows: every monthly row agrees with the printed list; one quarterly row
    # carries a wrong year.
    for row in lines[1:17]:
        period, kind, date = [field.strip() for field in row.split("\t")[:3]]
        year, part = int(period[:4]), int(period[4:])
        wanted = due_date(year, part if kind == "m" else part * 3)
        if iso(date) != wanted:
            if (period, date) != ("20263", "10/20/2025"):
                sys.exit(f"the due date of {period} is {date}, not {wanted}")
            log.append(f"due-date row of quarter 20263 reads {date}: the year is a typo, the rule gives {wanted}; not used")
        if wanted not in PRINTED:
            sys.exit(f"the due date {wanted} of {period} is not a printed date")
    for month in range(1, 12):
        if due_date(2026, month) != PRINTED[month]:
            sys.exit(f"the rule does not give the printed date of month {month}")
    authorities = read_authorities(lines[17:], log)

    rules = [
        {"rule_id": "ustx.rate.state", "versions": [version(1, FLOOR, (
            "[01 §2.7 #55][01 §2.7 #46][research US] Tax Code §151.051(b): 6-1/4 percent of the sales price, "
            "last amended effective 1990-07-01; §151.101(b) sets the use tax at the same rate; header 0.0625 of "
            "the rate file of quarter 20264. The first day is the pack floor, not a legal date."
        ), {"rate": "0.0625"})]},
        {"rule_id": "ustx.cap.local", "versions": [version(1, FLOOR, (
            "[01 §2.7 #46][research US] Tax Code §321.101(f); 34 TAC §3.334(d)(1), (f): the local taxes "
            "together are at most 2 percent, so the combined maximum is 8.25 percent. The first day is the pack floor."
        ), {"cap": "0.02", "combined_maximum": "0.0825"})]},
        {"rule_id": "ustx.rate.single_local", "versions": [
            version(1, FLOOR, (
                "[01 §2.7 #45][01 §2.7 #37][research US TXR-25] Texas Register, TRD-202504613: the single local "
                "use tax rate of remote sellers is 1.75 percent for 2026-01-01 to 2026-12-31; rate file code "
                "1777779. The first day is the pack floor."
            ), {"rate": "0.0175"}),
            version(2, "2027-01-01", (
                "[01 §2.7 #45][research US, decision D12] Tax Code §151.0595(d): no rate certified for 2027 was "
                "found in the Texas Register issues of 2026-10-02 to 2026-12-25; no rule is in force from this "
                "day until a pack update carries the rate."
            )),
        ]},
        {"rule_id": "ustx.due", "versions": [version(1, FLOOR, (
            "[01 §2.7 #55][research US-U05, US-U06, decision D2] Tax Code §151.401, §111.053; 34 TAC "
            "§3.286(f)(1), (g)(2)(F): the 20th day of the month after the period, else the next day that is not "
            "a Saturday, a Sunday or a listed holiday. Holidays: the Federal Reserve K.8 list of 2026 and 2027, "
            "which the Comptroller's due-date page names. The 2026 dates and 2027-01-20 are as the Comptroller "
            "prints them; later 2027 dates are computed, not printed."
        ), {"day": "20", "holidays": HOLIDAYS, "holidays_through": "2027-12-31", "printed": PRINTED})]},
        {"rule_id": "ustx.return.frequency", "versions": [version(1, FLOOR, (
            "[research US-U04] Tax Code §151.401(b); 34 TAC §3.286(g) (effective 2020-01-01): quarterly under "
            "1,500 dollars of tax a quarter, yearly under 1,000 dollars a year on authorization, else monthly. "
            "Shown only; the registration row states the frequency."
        ), {"quarterly_under_a_quarter": "1500", "yearly_under_a_year": "1000"})]},
    ]
    for code in sorted(authorities):
        name, rate = authorities[code]
        payload = {"rate": rate, "name": name, "kind": KINDS[code[0]]}
        versions = [version(1, FLOOR, f"{SRC_FILE}{name} {code} {rate}", payload)]
        if code in CHANGED_2027:
            later = dict(payload, rate=CHANGED_2027[code])
            versions.append(version(2, "2027-01-01", f"{SRC_2027}{name} {code} {later['rate']}", later))
        if code in ABOLISHED_2027:
            versions.append(version(2, "2027-01-01", f"{SRC_2027}{name} {code} abolished"))
        rules.append({"rule_id": f"ustx.rate.local.{code}", "versions": versions})
    for code in list(CHANGED_2027) + ABOLISHED_2027:
        if code not in authorities:
            sys.exit(f"the code {code} of the January 2027 changes is not in the file")
    for code, name, rate in NEW_2027:
        if code in authorities:
            sys.exit(f"the new code {code} is already in the file")
        payload = {"rate": rate, "name": name, "kind": KINDS[code[0]]}
        rules.append({"rule_id": f"ustx.rate.local.{code}", "versions": [
            version(1, "2027-01-01", f"{SRC_2027}{name} {code} {rate}, new", payload)
        ]})
    rules.sort(key=lambda rule: rule["rule_id"])

    by_kind = {}
    for code in authorities:
        by_kind[KINDS[code[0]]] = by_kind.get(KINDS[code[0]], 0) + 1
    log.append(f"authorities of the file shipped: {len(authorities)} {dict(sorted(by_kind.items()))}")
    log.append(f"changes of 2027-01-01: {len(CHANGED_2027)} rates changed, {len(NEW_2027)} new, {len(ABOLISHED_2027)} abolished")
    log.append(f"rules written: {len(rules)}")
    with open(rules_path, "w", encoding="utf-8", newline="\n") as out:
        out.write('{"rules": [\n')
        out.write(",\n".join(json.dumps(rule, ensure_ascii=False) for rule in rules))
        out.write("\n]}\n")
    with open(log_path, "w", encoding="utf-8", newline="\n") as out:
        out.write("\n".join(log) + "\n")
    print("\n".join(log))


if __name__ == "__main__":
    main()
