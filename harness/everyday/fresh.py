"""Writing tasks that ramharness was not tuned on. They were written after its rules for texts, and are run
to see whether those hold elsewhere. Whoever tunes on one moves it to tasks.py and writes another.
"""

from __future__ import annotations

import csv
import io
import random
from pathlib import Path

from tasks import lacks, put, read, words, written


def table(folder: Path, name: str, rows: list[list]) -> None:
    out = io.StringIO()
    csv.writer(out, lineterminator="\n").writerows(rows)
    (folder / name).write_text(out.getvalue(), encoding="utf-8")


# ---- visits to three libraries -------------------------------------------------

BRANCHES = {"Harbour": 210, "Hillside": 150, "Station": 185}
DAYS = {"Mon": 0.8, "Tue": 1.0, "Wed": 1.1, "Thu": 0.9, "Fri": 0.85, "Sat": 1.5}


def visits() -> list[list]:
    rng = random.Random(29)
    rows = []
    for week in range(1, 9):
        for branch, usual in BRANCHES.items():
            for day, share in DAYS.items():
                people = round(usual * share * rng.uniform(0.7, 1.3))
                if branch == "Hillside" and week == 5:
                    people = 0  # closed for a week
                rows.append([week, day, branch, people, round(people * rng.uniform(0.35, 0.75))])
    return rows


def seen(**where) -> int:
    at = {"week": 0, "day": 1, "branch": 2}
    return sum(row[3] for row in visits() if all(row[at[k]] == v for k, v in where.items()))


def summary(reply, folder):
    text = read(folder, "summary.md")
    if not text:
        return written(folder, "summary.md")
    day = max(DAYS, key=lambda d: seen(day=d))
    wrong = lacks(text, str(sum(r[3] for r in visits())), *[str(seen(branch=b)) for b in BRANCHES], day, "Hillside")
    return wrong + ([f"{words(text)} words, 300 allowed"] if words(text) > 330 else [])


# ---- a survey --------------------------------------------------------------------

SAID = [
    ("Accounts", 4, "The new booking tool saves me an hour a week."), ("Accounts", 2, "Cannot find old bookings since the switch."),
    ("Accounts", 3, ""), ("Accounts", 2, "Search is slow and old bookings are gone."), ("Field", 5, "Works on my phone, finally."),
    ("Field", 4, "Good, but it logs me out twice a day."), ("Field", 5, ""), ("Field", 1, "No signal at the quarry, so I cannot use it there."),
    ("Field", 4, "Quick. The map helps."), ("Office", 3, "Fine. Training was too short."), ("Office", 2, "It logs me out all the time."),
    ("Office", 4, "Like the calendar view."), ("Office", 3, "Old bookings are missing, had to phone people."), ("Office", 5, ""),
    ("Workshop", 2, "Nobody showed us how it works."), ("Workshop", 1, "We share one computer; it logs out the last person."), ("Workshop", 3, ""),
]


def survey(folder: Path) -> None:
    table(folder, "survey.csv", [["team", "score_1_to_5", "comment"], *[list(row) for row in SAID]])


def findings(reply, folder):
    text = read(folder, "findings.md")
    if not text:
        return written(folder, "findings.md")
    mean = sum(row[1] for row in SAID) / len(SAID)
    return lacks(text, "17", f"{mean:.1f}|{mean:.2f}", "old bookings|older bookings|past bookings", "log", "training|showed|shown", "Workshop", "Field")


# ---- an incident -------------------------------------------------------------------

LOG = """2026-03-12 08:58 backup finished, 41 GB
2026-03-12 09:14 deploy 4.2.0 started by ines
2026-03-12 09:16 deploy 4.2.0 finished
2026-03-12 09:21 orders: 3 errors in the last minute (usual: 0)
2026-03-12 09:24 orders: 140 errors in the last minute
2026-03-12 09:25 alert sent to on-call (tomas)
2026-03-12 09:41 orders: 152 errors in the last minute
2026-03-12 09:47 rollback to 4.1.7 started by tomas
2026-03-12 09:49 rollback finished
2026-03-12 09:52 orders: 0 errors in the last minute
2026-03-12 10:30 orders refused between 09:21 and 09:52: 611, from 388 customers
"""
CHAT = """[09:26] tomas: got the alert, on the train, no laptop for 15 minutes
[09:31] ines: could be the database? it had a slow morning
[09:40] tomas: at a desk now
[09:44] ines: not the database, its load is normal. 4.2.0 expects the column delivery_slot and it is not there
[09:45] tomas: the migration did not run?
[09:46] ines: it is a separate step since January, I did not know. the page about deploys does not say so
[09:47] tomas: rolling back
[09:55] tomas: all quiet. customers got an error page, nobody was charged
[10:05] ruth: support has 23 tickets about it. what do I tell them?
[10:12] ines: I will add the step to the deploy page today
[10:15] tomas: and I will make the deploy stop when a migration is missing, by Friday 20 March
"""


def incident_files(folder: Path) -> None:
    put("server.log", LOG)(folder)
    put("chat.txt", CHAT)(folder)


def incident(reply, folder):
    text = read(folder, "incident.md")
    if not text:
        return written(folder, "incident.md")
    return lacks(text, "611", "388", "09:21|9:21", "09:52|9:52", "09:47|9:47", "31 min|31-min", "delivery_slot", "migration", "20 March|March 20|2026-03-20", "23")


# ---- three quotes --------------------------------------------------------------------

QUOTES = {
    "alder.txt": """Alder Roofing. Quote for the hall roof, 240 square metres.
Price: 96 euros per square metre, all material included. Scaffold: 2,900 euros.
Start: 4 weeks after the order. Work takes 12 working days. Guarantee: 10 years.
The price holds until 30 April. Payment: 30% with the order, the rest when done.
""",
    "brandt.txt": """Brandt & Daughters. Hall roof, fixed price 24,500 euros.
Scaffold is included. Not included: taking away the old tiles (we estimate 1,800 euros).
We can start in 9 weeks. 8 working days. Guarantee 15 years on material, 5 on our work.
Payment when done.
""",
    "corvi.txt": """Corvi Tetti. 240 sqm at 88 euros. Scaffold 3,400 euros. Old tiles taken away for 900 euros.
Start: 2 weeks after the order. 15 working days. Guarantee: 5 years.
Payment: half with the order, half when done.
""",
    "need.txt": """What the board said on 2 March:
- at most 27,000 euros in all
- the roof must be done before the summer fair on 13 June; we order on 1 April
- old tiles have to go
- a long guarantee matters more to us than a few hundred euros
""",
}


def quotes(folder: Path) -> None:
    for name, text in QUOTES.items():
        put(name, text)(folder)


def memo(reply, folder):
    text = read(folder, "memo.md")
    if not text:
        return written(folder, "memo.md")
    # Alder 240 x 96 + 2,900 (the old tiles are not mentioned), Brandt 24,500 + 1,800, Corvi 240 x 88 + 3,400 + 900.
    wrong = lacks(text, "25940", "26300", "25420", "Alder", "Brandt", "Corvi", "guarantee", "13 June|June 13")
    return wrong + ([f"{words(text)} words, 400 allowed"] if words(text) > 440 else [])


TASKS = [
    dict(id="fresh-visits", group="fresh", judge=True, files=lambda f: table(f, "visits.csv", [["week", "day", "branch", "visitors", "loans"], *visits()]), output="summary.md", check=summary, turns=[
        "visits.csv has eight weeks of visitors to our three libraries. Write summary.md for the town council: how many came in all and to each library, the busiest day of the week, and anything they should know. At most 300 words."]),
    dict(id="fresh-survey", group="fresh", judge=True, files=survey, output="findings.md", check=findings, turns=[
        "survey.csv is what people here said about the new booking tool. Write findings.md for the head of IT: how it was received, what the problems are and what to do first."]),
    dict(id="fresh-incident", group="fresh", judge=True, files=incident_files, output="incident.md", check=incident, turns=[
        "Write incident.md about this morning's outage from server.log and chat.txt: what happened, how long, who was affected, the cause, and what will be done. It goes to everyone in the firm, so blame nobody."]),
    dict(id="fresh-quotes", group="fresh", judge=True, files=quotes, output="memo.md", check=memo, turns=[
        "We have three quotes for the hall roof, and need.txt says what the board wants. Write memo.md for the board: compare the three and recommend one. At most 400 words."]),
]
