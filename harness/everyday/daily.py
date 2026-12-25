"""Ten small jobs of an ordinary week, written on 26 December 2026 after ramharness was finished for them:
nobody tuned on one. Whoever does moves it to tasks.py and writes another.

Every answer can be checked, by a sum, a rule or a file; the two letters are scored by a judge as well.
"""

from __future__ import annotations

import csv
import io
import re
from pathlib import Path

from tasks import lacks, plain, put, read, words, written


def rows_of(folder: Path, name: str) -> list[dict]:
    return [{(k or "").strip(): (v or "").strip() for k, v in row.items() if isinstance(v, str)} for row in csv.DictReader(io.StringIO(read(folder, name)))]


def short(text: str, most: int) -> list[str]:
    return [f"{words(text)} words, {most} allowed"] if words(text) > most * 1.1 else []


# ---- a bill for five, in chat -------------------------------------------------

def bill(reply, folder):
    # Food 4,200 for five and drinks 1,500 for three, plus 10%: 924 without drinks, 1,474 with. Then Meera pays Dev's part.
    return lacks(reply, "2398", "1474", "924") + short(reply, 150)


# ---- two loans, in chat ---------------------------------------------------------

def monthly(loan: float, rate: float, months: int) -> float:
    r = rate / 1200
    return loan * r * (1 + r) ** months / ((1 + r) ** months - 1)


def loans(reply, folder):
    # 600,000 less 100,000 paid first; A: 9.5% over 60 months; B: 8.75% over 60 months and a fee of 12,000.
    a, b = monthly(500_000, 9.5, 60), monthly(500_000, 8.75, 60)
    near = lambda x, by: "|".join(str(round(x) + d) for d in range(-by, by + 1))  # noqa: E731
    text = plain(reply)
    wrong = lacks(reply, near(a, 3), near(b, 3))
    gap = a * 60 - (b * 60 + 12_000)  # A costs less by about 1,100
    said = [int(n) for n in re.findall(r"\d+", text)]
    return wrong + ([] if any(abs(n - abs(gap)) <= 250 for n in said) else [f"the difference in all is {abs(gap):.0f}"])


# ---- contacts -------------------------------------------------------------------

MESSY = """Name,E-mail,phone,Joined
asha rao,Asha.Rao@Example.org,098450 11223,3/11/2024
"Pinto, Leo",leo@example.org,+91-98860-45678,2024-07-19
MEENA IYER,meena.iyer@example.org,9900112233,21.01.2023
Asha Rao,asha.rao@example.org ,+91 98450 11223,03/11/2024
Farid Khan,farid@example.org,,15/08/2022
"D'Souza, Nina",nina.dsouza@example.org,(0)97411 90909,2023-12-05
farid khan,FARID@example.org,98765 01234,15/08/2022
Omar Shaikh,,9811122233,09/02/2024
"""
CLEAN = {
    ("Asha Rao", "asha.rao@example.org", "+919845011223", "2024-11-03"), ("Farid Khan", "farid@example.org", "+919876501234", "2022-08-15"),
    ("Leo Pinto", "leo@example.org", "+919886045678", "2024-07-19"), ("Meena Iyer", "meena.iyer@example.org", "+919900112233", "2023-01-21"),
    ("Nina D'Souza", "nina.dsouza@example.org", "+919741190909", "2023-12-05"), ("Omar Shaikh", "", "+919811122233", "2024-02-09"),
}


def contacts(reply, folder):
    if written(folder, "clean.csv"):
        return written(folder, "clean.csv")
    rows = rows_of(folder, "clean.csv")
    if not rows or list(rows[0]) != ["name", "email", "phone", "joined"]:
        return [f"the columns are {list(rows[0]) if rows else 'missing'}"]
    got = [tuple(row.get(k, "") for k in ("name", "email", "phone", "joined")) for row in rows]
    wrong = [f"wrong or extra: {row}" for row in got if row not in CLEAN] + [f"missing: {row}" for row in CLEAN if row not in got]
    if len(got) != len(set(got)):
        wrong.append("a person is there twice")
    if [row[0] for row in got] != sorted(row[0] for row in got):
        wrong.append("not sorted by name")
    return wrong + ([] if read(folder, "contacts.csv") == MESSY else ["contacts.csv was changed"])


# ---- a full downloads folder -------------------------------------------------------

LOOSE = {
    "IMG_2041.jpg": "jpeg one", "IMG_2041 (1).jpg": "jpeg one", "beach.PNG": "png two", "scan.jpeg": "jpeg three",
    "invoice-march.pdf": "pdf march", "invoice-march-final.pdf": "pdf march, second version", "tickets.pdf": "pdf tickets", "tickets copy.pdf": "pdf tickets",
    "notes.txt": "buy milk", "cv.docx": "docx cv", "budget.xlsx": "xlsx budget", "song.mp3": "mp3 song", "talk.m4a": "m4a talk",
    "holiday.mp4": "mp4 holiday", "setup.exe": "exe", "archive.tar.gz": "gz", "README": "no ending",
}
KINDS = {"Pictures": {"IMG_2041.jpg", "beach.PNG", "scan.jpeg"}, "Documents": {"invoice-march.pdf", "invoice-march-final.pdf", "tickets.pdf", "notes.txt", "cv.docx", "budget.xlsx"},
         "Media": {"song.mp3", "talk.m4a", "holiday.mp4"}, "Other": {"setup.exe", "archive.tar.gz", "README"}, "Duplicates": {"IMG_2041 (1).jpg", "tickets copy.pdf"}}


def downloads(folder: Path) -> None:
    (folder / "downloads").mkdir()
    for name, text in LOOSE.items():
        (folder / "downloads" / name).write_text(text, encoding="utf-8")


def sorted_files(reply, folder):
    at = folder / "downloads"
    if not at.is_dir():
        return ["the folder downloads is gone"]
    wrong = []
    kinds = {kind: set(names) for kind, names in KINDS.items()}
    if (at / "Documents" / "README").is_file():  # as good a place as Other
        kinds["Other"].remove("README")
        kinds["Documents"].add("README")
    for kind, names in kinds.items():
        there = {f.name for f in (at / kind).iterdir()} if (at / kind).is_dir() else set()
        wrong += [f"{kind} lacks {name}" for name in sorted(names - there)] + [f"{kind} has {name}" for name in sorted(there - names)]
        wrong += [f"{name} was changed" for name in sorted(names & there) if (at / kind / name).read_text(encoding="utf-8") != LOOSE[name]]
    return wrong + [f"left over: {f.name}" for f in sorted(at.iterdir()) if f.name not in KINDS]


# ---- a rota --------------------------------------------------------------------------

RULES = """Rota for the front desk, Monday to Saturday, one person in the morning and one in the afternoon.

- Ana does not work on Wednesdays, and never in the afternoon.
- Ben can only work Tuesday, Thursday and Saturday.
- Chitra works at most four shifts.
- Dev does not work on Mondays or Saturdays.
- Nobody works twice on one day.
- Nobody works more than four shifts.
- Everyone works at least two shifts.
- Whoever works Friday afternoon is off on Saturday.
"""
WEEK = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"]


def rota(reply, folder):
    if written(folder, "rota.csv"):
        return written(folder, "rota.csv")
    rows = {row.get("day", ""): (row.get("morning", ""), row.get("afternoon", "")) for row in rows_of(folder, "rota.csv")}
    if list(rows) != WEEK:
        return [f"the days are {list(rows)}"]
    wrong = []
    shifts = [(day, part, who) for day, pair in rows.items() for part, who in zip(("morning", "afternoon"), pair)]
    for day, part, who in shifts:
        if who not in ("Ana", "Ben", "Chitra", "Dev"):
            wrong.append(f"{day} {part}: {who or 'nobody'}")
        if who == "Ana" and (day == "Wednesday" or part == "afternoon"):
            wrong.append(f"Ana on {day} {part}")
        if who == "Ben" and day not in ("Tuesday", "Thursday", "Saturday"):
            wrong.append(f"Ben on {day}")
        if who == "Dev" and day in ("Monday", "Saturday"):
            wrong.append(f"Dev on {day}")
    wrong += [f"{pair[0]} twice on {day}" for day, pair in rows.items() if pair[0] == pair[1]]
    counts = {who: sum(w == who for _, _, w in shifts) for who in ("Ana", "Ben", "Chitra", "Dev")}
    wrong += [f"{who} works {n} shifts" for who, n in counts.items() if not 2 <= n <= 4]
    if rows["Friday"][1] in rows["Saturday"]:
        wrong.append(f"{rows['Friday'][1]} works Friday afternoon and Saturday")
    return wrong


# ---- who does what, from a mail thread ---------------------------------------------------

MAILS = """From: Ruth, Mon 4 May 2026
Hi all, for the open day on Saturday 30 May: Sam, please book the hall by this Friday. Ines, can you do the poster? A draft by the 14th would be good.

From: Sam, Mon 4 May 2026
Will do. The hall wants a deposit of 150, who pays?

From: Ines, Tue 5 May 2026
Poster is fine, but I am away until the 17th. Can I send the draft on the 20th?

From: Ruth, Tue 5 May 2026
The 20th works, Ines. Sam, I will pay the deposit tomorrow. We also need someone for the food.

From: Karim, Wed 6 May 2026
I can ask the bakery, I will have a price by Monday the 11th.

From: Ruth, Wed 6 May 2026
Deposit is paid. Thank you Karim. Sam, no need to book the hall any more by the way, they did it when I paid. Could you find four helpers instead, by the 22nd?

From: Sam, Thu 7 May 2026
Yes, I will.
"""


def actions(reply, folder):
    if written(folder, "todo.csv"):
        return written(folder, "todo.csv")
    rows = rows_of(folder, "todo.csv")
    if not rows or list(rows[0]) != ["who", "what", "by"]:
        return [f"the columns are {list(rows[0]) if rows else 'missing'}"]
    got = sorted((row["who"], row["by"]) for row in rows)
    want = [("Ines", "2026-05-20"), ("Karim", "2026-05-11"), ("Sam", "2026-05-22")]
    return [] if got == want else [f"open are {want}, got {got}"]


# ---- a budget as a workbook ---------------------------------------------------------------

SPENT = [("2026-01-05", "Rent", 14000), ("2026-01-09", "Food", 3120), ("2026-01-17", "Travel", 860), ("2026-01-23", "Food", 2745), ("2026-02-05", "Rent", 14000), ("2026-02-08", "Health", 1900),
         ("2026-02-11", "Food", 3380), ("2026-02-20", "Travel", 2310), ("2026-02-26", "Food", 2295), ("2026-03-05", "Rent", 14500), ("2026-03-12", "Food", 3010), ("2026-03-19", "Travel", 640),
         ("2026-03-28", "Food", 2980)]


def expenses(folder: Path) -> None:
    put("expenses.csv", "date,category,amount\n" + "".join(f"{d},{c},{a}\n" for d, c, a in SPENT))(folder)


def budget(reply, folder):
    from openpyxl import load_workbook
    try:
        book = load_workbook(folder / "budget.xlsx")
    except Exception as err:  # noqa: BLE001 - whatever is wrong with the file is the finding
        return [f"budget.xlsx does not open: {err}"]
    cells = [cell for sheet in book for row in sheet.iter_rows() for cell in row if cell.value is not None]
    texts = [str(cell.value) for cell in cells]
    wrong = [f"missing: {name}" for name in ("Rent", "Food", "Travel", "Health") if not any(name in t for t in texts)]
    if sum(t.startswith("=") for t in texts) < 5:
        wrong.append("the totals are not formulas")
    # The answers in the reply: February is the dearest month, food is 17,530 in all.
    return wrong + lacks(reply, "February|Feb", "17530", "65740")


# ---- a question to three rule books ----------------------------------------------------------

HANDBOOK = """# Staff handbook, January 2025

## Leave
Everyone has 24 days of paid leave a year. In the first year it is 2 days for each full month worked.
Up to 6 days may be carried into the next year. They are lost if not taken by 31 March.

## Notice
The notice period is 30 days.
"""
CHANGE = """# Changes to the handbook, from 1 January 2026

1. Up to 10 days may now be carried over. They have to be taken by 30 June.
2. The notice period is 60 days for team leads. For everyone else it stays as it is.
"""
FACTS = """Priya Nair. Joined 14 August 2023. Team lead since 1 February 2026.
Leave: 24 days a year. 9 days left on 31 December 2025. Taken in 2026 so far: 12 days (all before 30 April).
"""


def handbook(folder: Path) -> None:
    put("handbook.md", HANDBOOK)(folder)
    put("changes-2026.md", CHANGE)(folder)
    put("priya.txt", FACTS)(folder)


def leave(reply, folder):
    # 24 + 9 carried over (10 allowed) - 12 taken = 21; as a lead 60 days from 1 June 2026 is 31 July.
    return lacks(reply, "21", "60", "31 July|July 31|31st July|2026-07-31|31 jul") + short(reply, 250)


# ---- a shorter letter -----------------------------------------------------------------------------

LONG = """Dear residents,

It is with a certain amount of regret, but also with considerable optimism with respect to the final outcome, that the management committee finds itself in the position of having to inform you that, owing to works of an essential nature being carried out on the main water pipe by the municipal water authority, the supply of water to Blocks B and C will be subject to an interruption on Tuesday 9 June between the hours of 10:00 and 16:00. Block A is, we are pleased to be able to say, not affected by the aforementioned works.

In view of the foregoing, residents are kindly advised to give consideration to the storing of a sufficient quantity of water in advance of the interruption. Please be further advised that, following the restoration of the supply, the water may present a brownish discolouration for a limited period of time; it is recommended that the tap be left running for approximately five minutes before use is made of the water. The lift in Block C will likewise not be in operation during the same hours, as the opportunity will be taken to carry out its annual inspection.

Residents who may have a requirement for assistance, for example with the carrying of water, are invited to contact Mr Fernandes at the gate office on 555 0142 at the latest by Monday 8 June at 18:00.

The management committee
"""


def notice(reply, folder):
    text = read(folder, "notice.txt")
    if not text:
        return written(folder, "notice.txt")
    return lacks(text, "9 June|June 9", "10:00|10 am|10am|10 a.m", "16:00|4 pm|4pm|4 p.m", "Blocks B and C|Block B and C|Blocks B & C|B and C", "lift", "five minutes|5 minutes", "555 0142", "8 June|June 8", "Fernandes") + short(text, 110)


# ---- a page for the invitation -----------------------------------------------------------------------

def invitation(reply, folder):
    text = read(folder, "invitation.html")
    if not text:
        return written(folder, "invitation.html")
    outside = [url for url in re.findall(r"""(?:src|href)\s*=\s*["']?(https?://[^"'\s>]+)""", text) if not re.search(r"google\.[a-z.]+/maps|maps\.|openstreetmap|w3\.org", url)]
    wrong = [f"needs the internet: {outside[0]}"] if outside or "@import" in text else []
    if not re.search(r"mailto:lata@example\.org", text):
        wrong.append("the button does not write to lata@example.org")
    if "viewport" not in text:
        wrong.append("not made for a phone")
    return wrong + lacks(re.sub(r"<[^>]+>", " ", text), "Kabir", "7", "18 July|July 18|18th July|July 18th", "4 pm|4:00 pm|4pm|16:00|4:00", "12 Lake Road", "10 July|July 10|10th July|July 10th")


# ---- a formal letter -------------------------------------------------------------------------------------

CASE = """Order 88213, placed 2 March 2026 at Nordlys Lamps, paid by card: 189.00 euros.
Arrived 9 March. The glass was cracked. Pictures sent the same day to help@nordlys.example.
11 March, answer: "we will look into it". Nothing since. Asked again on 25 March and 7 April, no reply.
I want: my money back. A new lamp is no use any more, I bought another.
Today is 20 April 2026. I give them 14 days, then I ask my bank to take the payment back.
Me: Tomas Berg, tomas.berg@example.org
"""


def complaint(reply, folder):
    text = read(folder, "letter.txt")
    if not text:
        return written(folder, "letter.txt")
    return lacks(text, "88213", "189", "9 March|March 9", "cracked", "25 March|March 25", "7 April|April 7", "4 May|May 4", "bank", "Tomas Berg") + short(text, 220)


TASKS = [
    dict(id="daily-bill", group="daily", judge=False, check=bill, turns=[
        "Five of us had dinner: Asha, Ben, Dev, Meera and me. Food was 4,200 and drinks 1,500. Everyone shares the food, but only Asha, Meera and I had drinks. Add 10% tip to everything. Who pays what?",
        "Meera wants to pay for Dev too. What does each of us pay now?"]),
    dict(id="daily-loans", group="daily", judge=False, check=loans, turns=[
        "I need 600,000 for a car and can pay 100,000 of it myself. Bank A lends at 9.5% a year over 5 years, no fee. Bank B at 8.75% over 5 years, with a fee of 12,000 to pay at the start. Both are paid back monthly. What is the monthly payment at each, and which one costs less in all, and by how much?"]),
    dict(id="daily-contacts", group="daily", judge=False, files=put("contacts.csv", MESSY), check=contacts, turns=[
        "contacts.csv is a mess. Make clean.csv from it with the columns name, email, phone, joined: every person once (merge what belongs together), names as first name and surname with capitals, email in lower case, phone as +91 and ten digits without spaces, joined as YYYY-MM-DD (the dates with slashes and dots are day first). Leave empty what we do not know. Sort by name. Leave contacts.csv alone."]),
    dict(id="daily-downloads", group="daily", judge=False, files=downloads, check=sorted_files, turns=[
        "Tidy up the folder downloads: put every file into one of the folders Pictures, Documents, Media (sound and video) or Other in it. When two files have the same content, keep the one with the plain name there and move the copy to the folder Duplicates. Delete and change nothing."]),
    dict(id="daily-rota", group="daily", judge=False, files=put("rules.txt", RULES), check=rota, turns=[
        "Make next week's rota for the front desk from rules.txt. Write it to rota.csv with the columns day, morning, afternoon, one line for each day, with the full names of the days."]),
    dict(id="daily-actions", group="daily", judge=False, files=put("thread.txt", MAILS), check=actions, turns=[
        "It is 7 May 2026, evening. thread.txt is our mail about the open day. Write todo.csv with what is still open, columns who, what, by (dates as YYYY-MM-DD), one line for each open job."]),
    dict(id="daily-budget", group="daily", judge=False, files=expenses, check=budget, turns=[
        "Make budget.xlsx from expenses.csv: what I spent by category and month, with totals as formulas, so that I can change a number. Then tell me my dearest month, how much I spent on food in all, and the total."]),
    dict(id="daily-leave", group="daily", judge=False, files=handbook, check=leave, turns=[
        "Priya asks: how many days of leave does she have left this year, and if she hands in her notice on 1 June 2026, what is her last day? Answer from the files here."]),
    dict(id="daily-notice", group="daily", judge=True, files=put("long.txt", LONG), output="notice.txt", check=notice, turns=[
        "long.txt is a notice for our building that nobody will read. Write it again as notice.txt, in plain words, for a sheet on the door. At most 110 words, and nothing important may be lost."]),
    dict(id="daily-invitation", group="daily", judge=False, check=invitation, turns=[
        "Make invitation.html, one page for my son Kabir's 7th birthday: Saturday 18 July, 4 pm, 12 Lake Road. Parents will open it on their phones. A button lets them answer by email to lata@example.org, by 10 July. It has to work without the internet."]),
    dict(id="daily-complaint", group="daily", judge=True, files=put("facts.txt", CASE), output="letter.txt", check=complaint, turns=[
        "Write my letter to the lamp shop as letter.txt, from facts.txt. Firm but polite, at most 200 words, and name the date by which I want my money."]),
]
