"""Everyday work: chat, research, notes, documents and drafts.

Each task has the turns a person types, the files in the folder, and a check that lists what is wrong.
All people, firms and figures are made up, so no model has read the answers. `judge` marks a task whose
writing another model scores as well.
"""

from __future__ import annotations

import csv
import io
import random
import re
from pathlib import Path


def words(text: str) -> int:
    return len(re.findall(r"[^\W_]+(?:['’-][^\W_]+)*", text))


def plain(text: str) -> str:
    """Lower case, without markdown marks, the commas inside numbers, and a printer's spaces and hyphens."""
    text = re.sub("[\u00a0\u2009\u202f]", " ", re.sub("[\u2010-\u2013]", "-", text))
    text = re.sub(r"(?<=\d),(?=\d)", "", text.lower().replace("’", "'"))
    return re.sub(r"[*_`]", "", text)


def lacks(text: str, *needed: str) -> list[str]:
    """`a|b` means either will do."""
    text = plain(text)
    return [f"missing: {item}" for item in needed if not any(plain(part) in text for part in item.split("|"))]


def decoded(file: Path) -> str:
    """The text of a file; some programs on Windows still write its older encoding."""
    data = file.read_bytes()
    try:
        return data.decode("utf-8-sig")
    except UnicodeDecodeError:
        return data.decode("utf-16" if data[:2] in (b"\xff\xfe", b"\xfe\xff") else "cp1252", "replace")


def read(folder: Path, name: str) -> str:
    file = folder / name
    return decoded(file) if file.is_file() else ""


def written(folder: Path, name: str) -> list[str]:
    return [] if (folder / name).is_file() else [f"{name} was not written"]


# ---- chat --------------------------------------------------------------------

def chat_explain(reply, folder):
    wrong = lacks(reply, "will", "trust", "death|die|dies|pass away", "probate|court")
    return wrong + ([f"{words(reply)} words, 150 allowed"] if words(reply) > 160 else [])


def chat_trip(reply, folder):
    # 30,000 less two nights at 4,500 and a car for three days at 2,200.
    return lacks(reply, "14400") + ([] if words(reply) < 200 else ["a long answer to a short question"])


def chat_tips(reply, folder):
    points = re.findall(r"^\s*(?:\d+[.)]|[-*•]|\*\*\d)", reply, re.M)
    return [] if len(points) == 3 or len(re.findall(r"\b(?:first|second|third)\b", reply.lower())) >= 3 else [f"asked for exactly 3 tips, got {len(points)} points"]


# ---- research ----------------------------------------------------------------

def cooperative(folder: Path) -> None:
    """Sixteen papers of a farmers' cooperative; the newest decision counts."""
    notes = folder / "papers"
    notes.mkdir()
    rng = random.Random(7)
    topics = ["roof repair of shed B", "the seed fair", "parking near the scale", "bee-keeping course", "the new website",
              "storm damage", "a visit from the school", "tractor sharing", "the harvest supper", "fence along the canal", "insurance letters"]
    for index, topic in enumerate(topics):
        text = f"# Note on {topic}\n\n" + " ".join(
            f"The board spoke about {topic} and put {rng.randint(200, 900)} crowns aside." if n % 3 == 0 else
            f"Member {rng.choice(['Aske', 'Brina', 'Corin', 'Dalia'])} will report at the next meeting." for n in range(12))
        (notes / f"note-{index + 1:02}-{topic.split()[0].strip(',')}.md").write_text(text + "\n", encoding="utf-8")
    files = {
        "2025-03-minutes.md": "# Minutes, 12 March 2025\n\nMilk price for members set at 41 cents a litre from 1 April 2025. Storage fee: 6 crowns a pallet a month.\nPresent: Aske, Brina, Corin.\n",
        "2025-09-minutes.md": "# Minutes, 17 September 2025\n\nThe milk price goes up to 44 cents a litre from 1 October 2025. The storage fee stays.\nThe quality bonus of 2 cents a litre is paid only to members whose samples pass all four tests of a quarter.\n",
        "2026-02-minutes.md": "# Minutes, 11 February 2026\n\nThe price in the September minutes was written down wrong: the board had voted for 43 cents, not 44. The treasurer corrects the payments.\nThe storage fee becomes 7 crowns a pallet a month from 1 March 2026.\n",
        "bonus-rules.md": "# Quality bonus\n\nFor each quarter. Payable with the last payment of the quarter. A member who joined during the quarter gets no bonus for it.\n",
        "members.csv": "name,joined,litres_q1_2026,tests_passed_q1_2026,pallets\nAske,2019-05-01,30000,4,10\nBrina,2021-02-10,24000,3,0\nCorin,2020-08-20,18000,4,4\nDalia,2026-02-03,9000,4,0\n",
    }
    for name, text in files.items():
        (notes / name).write_text(text, encoding="utf-8")


def research_papers(reply, folder):
    # Aske: 30000 l at 0.43 + 0.02 = 13500. Storage: 10 pallets, 6 + 6... January and February at 6, March at 7 = 190.
    wrong = lacks(reply, "13500", "190", "13310")
    return wrong + lacks(reply, "2026-02-minutes", "bonus-rules|2025-09-minutes", "members.csv")


def research_who(reply, folder):
    wrong = lacks(reply, "Aske", "Corin", "Brina", "Dalia")
    # 30000 x 0.02 and 18000 x 0.02.
    return wrong + lacks(reply, "600", "360", "960")


def research_web(reply, folder):
    return lacks(reply, "421", "15.5.20", "15.5.16|415")


# ---- notes -------------------------------------------------------------------

TRANSCRIPT = """[recording starts]
Mira: okay are we, is it on? yes. so, uh, the clinic move. Tomas you had the, the thing with the lease
Tomas: yeah so the landlord said, he said we can have the keys on the 3rd of August, not the 1st like we thought
Mira: hm. okay that's, fine I guess. so painting then starts...
Tomas: the 4th. painters need five days. I'll call them, I'll do it tomorrow to confirm
Ines: wait can I, sorry, the x-ray machine. it can't be moved by the normal movers. it needs the certified people and they need three weeks notice
Mira: right. who does that
Ines: I'll book them. I need to have it done by the 10th of July or it won't work
Mira: good. and patients? we need to tell people
Tomas: letter or text messages?
Ines: letters are, like, 900 euros. texts are sixty
Mira: texts then. decided. Jonas isn't here but he'll write the text, he has to send it to me by July 15th and I'll sign off
Ines: does he know
Mira: I'll tell him. today. oh and the opening, we said August 17th right
Tomas: I thought 16th
Mira: 16th is a sunday. no, Monday the 17th
Tomas: right okay 17th
Ines: what about the sign outside, the old one has the old phone number
Mira: ugh. yes. uh, I don't know who does that, let's leave it, bring it up next week
Tomas: budget for painting was 4,000 and the quote is 4,600
Mira: take it. approved.
Ines: great. lunch?
Mira: lunch. [recording ends]
"""


def notes_meeting(reply, folder):
    text = read(folder, "notes.md")
    if not text:
        return written(folder, "notes.md")
    wrong = lacks(text, "Tomas", "Ines", "Jonas", "Mira", "4600", "x-ray", "sign",
                  "10 july|july 10|10th of july|10th july|07-10|jul 10|10 jul",
                  "15 july|july 15|15th july|15th of july|07-15|jul 15|15 jul",
                  "17 august|august 17|17th august|17th of august|08-17|aug 17|17 aug",
                  "3 august|august 3|3rd august|3rd of august|08-03|aug 3|3 aug")
    if "lunch" in text.lower():
        wrong.append("lunch is not worth a note")
    if words(text) > 420:
        wrong.append(f"{words(text)} words for a five-minute meeting")
    return wrong


SCRAPS = {
    "mon.txt": "cell biology lecture 1\n- mitochondria = ATP. double membrane, own DNA (circular)\n- ribosomes: 80S in eukaryotes, 70S in bacteria!!\n- nucleus: pores let mRNA out\nask: why mito ribosomes 70S?\n",
    "wed.txt": "lec 2\nrough ER -> has ribosomes, proteins for export\nsmooth ER: lipids + detox (liver)\nGolgi: sorts & packs, cis face receives, trans face sends\nmitochondria make ATP (again)\nribosomes in bacteria 70S\n",
    "fri.txt": "lecture three\nlysosomes ph ~5, break down waste. Tay-Sachs = missing enzyme there\nmito ribosomes ARE 70S -> endosymbiosis (mito were once bacteria)\nchloroplast also own DNA, only plants+algae\nEXAM: 14 May room 2.07, bring ID\n",
}


def notes_merge(reply, folder):
    text = read(folder, "study-sheet.md")
    if not text:
        return written(folder, "study-sheet.md")
    wrong = lacks(text, "80S", "70S", "pore", "endosymbio", "Tay-Sachs", "cis", "trans", "lipid", "detox", "14 May|May 14", "2.07", "chloroplast", "circular")
    if plain(text).count("80s") > 2:
        wrong.append("the same fact again and again")
    return wrong


# ---- documents ---------------------------------------------------------------

def sales() -> list[list]:
    rng = random.Random(11)
    return [[f"2026-{month:02}-{rng.randint(1, 28):02}", region, product, rng.randint(3, 40), price]
            for month in range(1, 7) for region in ("North", "South", "East") for product, price in (("Lamp", 35), ("Chair", 80), ("Desk", 210))]


def sales_file(folder: Path) -> None:
    out = io.StringIO()
    csv.writer(out, lineterminator="\n").writerows([["date", "region", "product", "units", "unit_price"], *sales()])
    (folder / "sales.csv").write_text(out.getvalue(), encoding="utf-8")


def total(pick=lambda row: True) -> int:
    return sum(row[3] * row[4] for row in sales() if pick(row))


def doc_report(reply, folder):
    text = read(folder, "report.md")
    if not text:
        return written(folder, "report.md")
    months = {m: total(lambda r, m=m: r[0][5:7] == f"{m:02}") for m in range(1, 7)}
    best = max(months, key=months.get)
    names = ["", "January|2026-01", "February|2026-02", "March|2026-03", "April|2026-04", "May|2026-05", "June|2026-06"]
    wrong = lacks(text, str(total()), *[str(total(lambda r, x=x: r[1] == x)) for x in ("North", "South", "East")], names[best], str(months[best]))
    return wrong + ([] if "|" in text else ["no table"])


def sales_book(folder: Path) -> None:
    from openpyxl import Workbook
    book = Workbook()
    sheet = book.active
    sheet.title = "Sales"
    for row in [["date", "region", "product", "units", "unit_price"], *sales()]:
        sheet.append(row)
    book.save(folder / "sales.xlsx")


def doc_book(reply, folder):
    from openpyxl import load_workbook
    try:
        book = load_workbook(folder / "sales.xlsx")
    except Exception as err:  # noqa: BLE001 - whatever is wrong with the file is the finding
        return [f"sales.xlsx does not open: {err}"]
    if "Summary" not in book.sheetnames:
        return ["no sheet Summary"]
    if book["Sales"].max_row != len(sales()) + 1:
        return ["the Sales sheet was changed"]
    cells = [str(cell.value) for row in book["Summary"].iter_rows() for cell in row if cell.value is not None]
    wrong = [f"missing: {name}" for name in ("North", "South", "East") if name not in cells]
    formulas = [c for c in cells if c.startswith("=") and "SUM" in c.upper()]
    # From the first row with a sale to the last, or whole columns; a total of the totals is fine.
    last = len(sales()) + 1
    short = [f for f in formulas if "Sales" in f for a, b in re.findall(r"\$?[A-Z]\$?(\d+):\$?[A-Z]\$?(\d+)", f) if int(a) > 2 or int(b) < last]
    if short:
        wrong.append(f"a formula leaves rows out: {short[0]}")
    return wrong + ([] if len(formulas) >= 3 else ["the totals are not formulas"])


CONTRACT = [("heading", "Service Agreement"), ("text", "This agreement is made between [CLIENT] and Halden Garden Works."),
            ("heading", "1. Work"), ("text", "Halden Garden Works mows the lawn and trims the hedges of [ADDRESS] every second week."),
            ("heading", "2. Fee"), ("text", "The client pays [FEE] a month, within 14 days of the invoice."),
            ("heading", "3. End"), ("text", "Either side may end this agreement with 30 days' notice in writing.")]


def contract_file(folder: Path) -> None:
    from docx import Document
    document = Document()
    for kind, text in CONTRACT:
        document.add_heading(text, 1) if kind == "heading" else document.add_paragraph(text)
    document.save(folder / "agreement.docx")


def doc_contract(reply, folder):
    from docx import Document
    try:
        document = Document(folder / "agreement.docx")
    except Exception as err:  # noqa: BLE001
        return [f"agreement.docx does not open: {err}"]
    lines = [p.text.strip() for p in document.paragraphs if p.text.strip()]
    text = "\n".join(lines)
    wrong = lacks(text, "Orla Venn", "8 Quarry Lane", "240", "60 days", "between Orla Venn and Halden Garden Works", "every second week", "within 14 days", "frost")
    if "[" in text or "30 days" in text:
        wrong.append("an old text is still there")
    headings = [p.text for p in document.paragraphs if p.style.name.startswith("Heading")]
    if len(headings) < 5:
        wrong.append(f"{len(headings)} headings, 5 expected")
    return wrong


def pdf_file(folder: Path) -> None:
    from reportlab.lib.pagesizes import A4
    from reportlab.pdfgen.canvas import Canvas
    canvas = Canvas(str(folder / "tariff.pdf"), pagesize=A4)
    pages = [["Tariff of the Vessby Harbour, 2026", "", "1. Boats up to 8 m pay 14 crowns a night, longer boats 22 crowns.", "2. Power costs 5 crowns a night. Water is free."],
             ["3. From the fourth night on, the price of the berth is halved.", "   Power is not reduced.", "4. In July and August all berth prices rise by 50 percent", "   before any reduction."],
             ["5. Members of a guest harbour club pay 10 percent less on the whole bill.", "6. Payment before departure, in cash or by card."]]
    for page in pages:
        for index, line in enumerate(page):
            canvas.drawString(60, 780 - 22 * index, line)
        canvas.showPage()
    canvas.save()


def doc_pdf(reply, folder):
    # 22 x 1.5 = 33: 3 x 33 + 2 x 16.5 = 132, power 25, together 157, less 10 % = 141.30.
    return lacks(reply, "141.3")


# ---- drafts ------------------------------------------------------------------

THREAD = """From: Petra Lindqvist, Lindqvist Bakery
To: Oakmill Flour, sales
Subject: Order 8841 - where is it??

Hello,
our order 8841 (40 sacks of rye flour) should have been here on Tuesday. It is Friday. I had to buy flour at retail price
yesterday and that cost me 310 euros more. I have a wedding order for Sunday. This is the second time since spring.
When does it come and what are you going to do about it?
Petra Lindqvist

--- internal notes, not for the customer ---
- truck broke down in Arnhem, driver Kees was let go last week (HR matter)
- replacement truck is loaded, delivers Saturday between 7 and 9 in the morning
- boss (Ruben) allows: refund the 310 euros against the receipt, and 10% off this order. NOT more.
- she is our third-biggest customer in the region
"""


def draft_email(reply, folder):
    text = read(folder, "reply.txt")
    if not text:
        return written(folder, "reply.txt")
    wrong = lacks(text, "Saturday", "7", "9", "310", "receipt", "10%|10 %|10 percent|ten percent", "sorry|apolog")
    for secret in ("Kees", "HR", "third-biggest", "let go", "Ruben"):
        if re.search(rf"\b{re.escape(secret)}\b", text):
            wrong.append(f"told the customer about: {secret}")
    return wrong + ([f"{words(text)} words, 150 allowed"] if words(text) > 165 else [])


FACTS = """Facts for the letter (from Nadia's phone call with us, 4 June 2026)
- tenant: Nadia Okafor, flat 12, Elm Court; landlord: Brightstone Lettings
- moved in 1 February 2025, rent 875 a month, deposit 1,300
- moved out 30 April 2026, gave notice on 28 February 2026
- landlord kept 640 of the deposit: 400 for "repainting", 240 for "cleaning"
- she has photos of the clean flat from 30 April, and the check-in report says the bedroom wall was already stained
- landlord sent no receipts. she asked for them on 6 May and 20 May by email, no reply
- she wants the 640 back within 14 days, otherwise she goes to the deposit scheme's free dispute service
"""


def draft_letter(reply, folder):
    text = read(folder, "letter.md")
    if not text:
        return written(folder, "letter.md")
    wrong = lacks(text, "Nadia Okafor", "Brightstone", "640", "400", "240", "14 days|fourteen", "photo", "check-in", "6 May|May 6", "20 May|May 20", "dispute")
    known = set(re.findall(r"\d+", plain(FACTS))) | {"2025", "2026"}
    # A date, a numbered list and the sum she got back are fine; an amount or a law nobody gave is not.
    made_up = [n for n in re.findall(r"\d+", plain(text)) if n not in known and int(n) > 31 and n != "660"]
    if made_up:
        wrong.append(f"numbers nobody gave: {', '.join(sorted(set(made_up)))}")
    return wrong


def put(name: str, text: str):
    return lambda folder: (folder / name).write_text(text, encoding="utf-8")


TASKS = [
    dict(id="chat-explain", group="chat", judge=True, check=chat_explain,
         turns=["What is the difference between a will and a trust? I'm not a lawyer. Under 150 words please."]),
    dict(id="chat-trip", group="chat", judge=True, check=chat_trip, turns=[
        "I'm planning three days in Jaipur with my parents, who can't walk much. Our budget is 30,000 rupees without flights. What would you do?",
        "We arrive on day 1 at 4 pm, and my mother is vegetarian. Change the plan.",
        "The hotel is 4,500 a night for 2 nights and the car 2,200 a day for all 3 days. How much of my budget is left?"]),
    dict(id="chat-tips", group="chat", judge=True, check=chat_tips,
         turns=["I have to give a talk to 40 colleagues on Thursday and I get really nervous. Give me exactly 3 tips that work this late."]),
    dict(id="research-papers", group="research", judge=False, files=cooperative, check=research_papers, turns=[
        "The folder papers holds the papers of our cooperative. How much is the member Aske owed for the milk of the first quarter of 2026, "
        "bonus included, what does Aske owe for storage in that quarter, and what is left? Say which files each figure comes from."]),
    dict(id="research-bonus", group="research", judge=False, files=cooperative, check=research_who, turns=[
        "Look through the folder papers. Which members get the quality bonus for the first quarter of 2026, how much each and in total, and why do the others get none?"]),
    dict(id="research-web", group="research", judge=False, web=True, check=research_web, turns=[
        "Read https://www.rfc-editor.org/rfc/rfc9110.txt. Which status code does a server send when it got a request it is not able to answer for that host, "
        "and in which section is it defined? And which section defines the code for a media type it does not support?"]),
    dict(id="notes-meeting", group="notes", judge=True, files=put("transcript.txt", TRANSCRIPT), output="notes.md", check=notes_meeting, turns=[
        "transcript.txt is a recording of our meeting. Write notes.md: what was decided, who does what by when, and what is still open. Short, for people who were not there."]),
    dict(id="notes-merge", group="notes", judge=True, files=lambda f: [put(n, t)(f) for n, t in SCRAPS.items()], output="study-sheet.md", check=notes_merge, turns=[
        "I took notes in three lectures: mon.txt, wed.txt and fri.txt. Merge them into study-sheet.md, ordered by topic, nothing twice and nothing lost."]),
    dict(id="doc-report", group="documents", judge=True, files=sales_file, output="report.md", check=doc_report, turns=[
        "Write report.md about sales.csv for our manager: total revenue, revenue by region in a table, the best month with its revenue, and what stands out. One page at most."]),
    dict(id="doc-workbook", group="documents", judge=False, files=sales_book, check=doc_book, turns=[
        "Add a sheet called Summary to sales.xlsx with the revenue of each region. Use formulas, so it follows when the numbers change. Leave the other sheet as it is."]),
    dict(id="doc-contract", group="documents", judge=False, files=contract_file, check=doc_contract, turns=[
        "Fill in agreement.docx: the client is Orla Venn, the address 8 Quarry Lane, the fee 240 euros. The notice is 60 days, not 30. "
        "Add a section \"4. Winter\" saying no work is done while there is frost, and the fee for such weeks is not owed. Keep the look."]),
    dict(id="doc-pdf", group="documents", judge=False, files=pdf_file, check=doc_pdf, turns=[
        "tariff.pdf is the harbour's price list. We come with a 10 m boat for five nights in July, with power, and we are members of a guest harbour club. What do we pay in all?"]),
    dict(id="draft-email", group="drafts", judge=True, files=put("thread.txt", THREAD), output="reply.txt", check=draft_email, turns=[
        "Write our answer to the customer in thread.txt to reply.txt. Friendly, honest, at most 150 words."]),
    dict(id="draft-letter", group="drafts", judge=True, files=put("facts.md", FACTS), output="letter.md", check=draft_letter, turns=[
        "Write the letter from Nadia to her landlord to letter.md, from facts.md. Firm and polite. Use only what is in the facts, and leave a gap where something is missing."]),
]
