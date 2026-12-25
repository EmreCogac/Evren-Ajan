"""Rebuilds the office fixtures: python generate.py

Standard library only, except `tarama.pdf`, which needs Pillow and a Turkish-capable
TrueType font (Arial or DejaVu Sans). All people and institutions are invented.
"""

import datetime
import pathlib
import zipfile
import zlib
from xml.sax.saxutils import escape, quoteattr

HERE = pathlib.Path(__file__).resolve().parent
XML = '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>\n'

SCHOOL = "Örnek Anadolu Lisesi (Sentetik)"
TITLE = SCHOOL + " - 9/A Not Çizelgesi"
GRADE_HEADERS = ["Sıra No", "Öğrenci Adı", "1. Sınav", "2. Sınav", "Ortalama",
                 "Kayıt Tarihi", "Devam Oranı", "Durum"]
# name, exam 1, exam 2, average, registration date, attendance, result
STUDENTS = [
    ("Deneme Çağlar", 80, 90, 85, "2026-09-14", 0.95, "Geçti"),
    ("Test Şahin", 65, 70, 67.5, "2026-09-14", 1, "Geçti"),
    ("Örnek Işık", 55, None, 55, "2026-09-15", 0.9, "Geçti"),
    ("Numune İnci", 40, 45, 42.5, "2026-09-16", 0.8, "Kaldı"),
    ("Kurgu Öztürk", 100, 95, 97.5, "2026-09-17", 1, "Geçti"),
]
CLASS_AVERAGE = 69.5
ABSENCES = [("Deneme Çağlar", 2, True), ("Test Şahin", 0, False), ("Numune İnci", 9, False)]
ABSENCE_TOTAL = 11
ROLL_HEADERS = ["Öğrenci", "Pazartesi", "Salı", "Çarşamba"]


def write_zip(name, parts, stored=()):
    with zipfile.ZipFile(HERE / name, "w") as z:
        for path, data in parts:
            info = zipfile.ZipInfo(path, (1980, 1, 1, 0, 0, 0))
            info.create_system = 0
            info.compress_type = zipfile.ZIP_STORED if path in stored else zipfile.ZIP_DEFLATED
            z.writestr(info, data.encode("utf-8"))


def relationships(items):
    base = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/"
    body = ""
    for rid, kind, target in items:
        url = ("http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties"
               if kind == "core" else base + kind)
        body += f'<Relationship Id="{rid}" Type="{url}" Target="{target}"/>'
    return (XML + '<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">'
            + body + "</Relationships>")


def content_types(overrides):
    main = "application/vnd.openxmlformats-"
    body = "".join(f'<Override PartName="/{p}" ContentType="{main}{t}+xml"/>' for p, t in overrides)
    return (XML + '<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">'
            '<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>'
            '<Default Extension="xml" ContentType="application/xml"/>' + body + "</Types>")


def core_props(title):
    return (XML + '<cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" '
            f'xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>{escape(title)}</dc:title></cp:coreProperties>')


CORE_TYPE = ("docProps/core.xml", "package.core-properties")


# ---------------------------------------------------------------- xlsx

# cellXfs indexes
PLAIN, BOLD, TWO_DECIMALS, DATE, PERCENT, TITLE_STYLE = range(6)


def make_xlsx():
    shared = []

    def s(ref, text, style=PLAIN):
        if text not in shared:
            shared.append(text)
        return f'<c r="{ref}" s="{style}" t="s"><v>{shared.index(text)}</v></c>'

    def n(ref, value, style=PLAIN):
        return f'<c r="{ref}" s="{style}"><v>{value}</v></c>'

    def f(ref, formula, value, style=PLAIN):
        kind = ' t="str"' if isinstance(value, str) else ""
        return f'<c r="{ref}" s="{style}"{kind}><f>{escape(formula)}</f><v>{escape(str(value))}</v></c>'

    def serial(iso):
        return (datetime.date.fromisoformat(iso) - datetime.date(1899, 12, 30)).days

    def sheet(rows, widths, merges=()):
        cols = "".join(f'<col min="{i}" max="{i}" width="{w}" customWidth="1"/>'
                       for i, w in enumerate(widths, 1))
        data = "".join(f'<row r="{i}">{"".join(cells)}</row>' for i, cells in enumerate(rows, 1))
        merge = ""
        if merges:
            merge = (f'<mergeCells count="{len(merges)}">'
                     + "".join(f'<mergeCell ref="{m}"/>' for m in merges) + "</mergeCells>")
        return (XML + '<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">'
                f"<cols>{cols}</cols><sheetData>{data}</sheetData>{merge}</worksheet>")

    grades = [[s("A1", TITLE, TITLE_STYLE)],
              [s(f"{'ABCDEFGH'[i]}2", h, BOLD) for i, h in enumerate(GRADE_HEADERS)]]
    for no, (name, e1, e2, avg, date, attend, result) in enumerate(STUDENTS, 1):
        r = no + 2
        row = [n(f"A{r}", no), s(f"B{r}", name), n(f"C{r}", e1)]
        if e2 is not None:  # the missing exam has no <c> at all
            row.append(n(f"D{r}", e2))
        row += [f(f"E{r}", f"AVERAGE(C{r}:D{r})", avg, TWO_DECIMALS),
                n(f"F{r}", serial(date), DATE),
                n(f"G{r}", attend, PERCENT),
                f(f"H{r}", f'IF(E{r}>=50,"Geçti","Kaldı")', result)]
        grades.append(row)
    grades.append([s("B8", "Sınıf Ortalaması", BOLD),
                   f("E8", "AVERAGE(E3:E7)", CLASS_AVERAGE, TWO_DECIMALS)])

    absences = [[s("A1", "Öğrenci", BOLD), s("B1", "Devamsız Gün", BOLD), s("C1", "Mazeretli", BOLD)]]
    for r, (name, days, excused) in enumerate(ABSENCES, 2):
        absences.append([s(f"A{r}", name), n(f"B{r}", days),
                         f'<c r="C{r}" t="b"><v>{int(excused)}</v></c>'])
    absences.append([
        '<c r="A5" t="inlineStr"><is><t>Toplam</t></is></c>',
        f("B5", "SUM(B2:B4)", ABSENCE_TOTAL),
    ])

    roll = [[s(f"{'ABCD'[i]}1", h, BOLD) for i, h in enumerate(ROLL_HEADERS)],
            [s("A2", "Deneme Çağlar")] + [s(f"{c}2", "Var") for c in "BCD"]]
    roll += [[s(f"{c}{r}", "Tatil") for c in "ABCD"] for r in (3, 4)]

    sheets = [("9-A Notları", sheet(grades, [9, 24, 10, 10, 11, 14, 13, 10], ["A1:H1"])),
              ("Devamsızlık", sheet(absences, [24, 15, 12])),
              ("Yoklama", sheet(roll, [24, 12, 12, 12]))]

    main_ns = "http://schemas.openxmlformats.org/spreadsheetml/2006/main"
    rel_ns = "http://schemas.openxmlformats.org/officeDocument/2006/relationships"
    workbook = (XML + f'<workbook xmlns="{main_ns}" xmlns:r="{rel_ns}"><sheets>'
                + "".join(f'<sheet name={quoteattr(name)} sheetId="{i}" r:id="rId{i}"/>'
                          for i, (name, _) in enumerate(sheets, 1))
                + "</sheets></workbook>")
    xf = '<xf numFmtId="{}" fontId="{}" fillId="0" borderId="0" xfId="0"{}/>'
    styles = (XML + f'<styleSheet xmlns="{main_ns}">'
              '<numFmts count="1"><numFmt numFmtId="164" formatCode="dd\\.mm\\.yyyy"/></numFmts>'
              '<fonts count="2"><font><sz val="11"/><name val="Calibri"/></font>'
              '<font><b/><sz val="11"/><name val="Calibri"/></font></fonts>'
              '<fills count="2"><fill><patternFill patternType="none"/></fill>'
              '<fill><patternFill patternType="gray125"/></fill></fills>'
              '<borders count="1"><border><left/><right/><top/><bottom/><diagonal/></border></borders>'
              '<cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs>'
              '<cellXfs count="6">'
              + xf.format(0, 0, "")
              + xf.format(0, 1, ' applyFont="1"')
              + xf.format(2, 0, ' applyNumberFormat="1"')
              + xf.format(164, 0, ' applyNumberFormat="1"')
              + xf.format(9, 0, ' applyNumberFormat="1"')
              + '<xf numFmtId="0" fontId="1" fillId="0" borderId="0" xfId="0" applyFont="1" applyAlignment="1">'
              '<alignment horizontal="center"/></xf>'
              '</cellXfs><cellStyles count="1"><cellStyle name="Normal" xfId="0" builtinId="0"/></cellStyles>'
              "</styleSheet>")
    strings = (XML + f'<sst xmlns="{main_ns}" uniqueCount="{len(shared)}">'
               + "".join(f"<si><t>{escape(t)}</t></si>" for t in shared) + "</sst>")

    ss = "officedocument.spreadsheetml."
    overrides = [("xl/workbook.xml", ss + "sheet.main"), ("xl/styles.xml", ss + "styles"),
                 ("xl/sharedStrings.xml", ss + "sharedStrings"), CORE_TYPE]
    overrides += [(f"xl/worksheets/sheet{i}.xml", ss + "worksheet") for i in range(1, 4)]
    rels = [(f"rId{i}", "worksheet", f"worksheets/sheet{i}.xml") for i in range(1, 4)]
    rels += [("rId4", "styles", "styles.xml"), ("rId5", "sharedStrings", "sharedStrings.xml")]
    parts = [("[Content_Types].xml", content_types(overrides)),
             ("_rels/.rels", relationships([("rId1", "officeDocument", "xl/workbook.xml"),
                                            ("rId2", "core", "docProps/core.xml")])),
             ("docProps/core.xml", core_props(TITLE)),
             ("xl/workbook.xml", workbook),
             ("xl/_rels/workbook.xml.rels", relationships(rels)),
             ("xl/styles.xml", styles),
             ("xl/sharedStrings.xml", strings)]
    parts += [(f"xl/worksheets/sheet{i}.xml", xml) for i, (_, xml) in enumerate(sheets, 1)]
    write_zip("sinif-listesi.xlsx", parts)


# ---------------------------------------------------------------- ods

ODS_NS = " ".join(f'xmlns:{k}="urn:oasis:names:tc:opendocument:xmlns:{v}"' for k, v in [
    ("office", "office:1.0"), ("style", "style:1.0"), ("text", "text:1.0"), ("table", "table:1.0"),
    ("fo", "xsl-fo-compatible:1.0"), ("number", "datastyle:1.0"), ("meta", "meta:1.0"),
    ("of", "of:1.2")])


def make_ods():
    def attrs(style="", repeat=1, extra=""):
        a = f' table:style-name="{style}"' if style else ""
        if repeat > 1:
            a += f' table:number-columns-repeated="{repeat}"'
        return a + extra

    def empty(repeat=1):
        return f"<table:table-cell{attrs(repeat=repeat)}/>"

    def cell(value_attrs, shown, style="", repeat=1, extra=""):
        return (f"<table:table-cell{attrs(style, repeat, extra)} {value_attrs}>"
                f"<text:p>{escape(shown)}</text:p></table:table-cell>")

    def s(text, style="", repeat=1, extra=""):
        return cell('office:value-type="string"', text, style, repeat, extra)

    def n(value, shown=None, style="", kind="float", extra=""):
        return cell(f'office:value-type="{kind}" office:value="{value}"',
                    shown if shown is not None else str(value), style, 1, extra)

    def formula(expr):
        return f" table:formula={quoteattr('of:=' + expr)}"

    def row(cells, repeat=1):
        a = f' table:number-rows-repeated="{repeat}"' if repeat > 1 else ""
        return f"<table:table-row{a}>{''.join(cells)}</table:table-row>"

    def table(name, columns, rows, width):
        # LibreOffice pads every sheet out to its full grid with repeat counts.
        cols = "".join(f'<table:table-column table:style-name="{c}"/>' for c in columns)
        cols += f'<table:table-column table:number-columns-repeated="{16384 - width}"/>'
        rows = [r.replace("</table:table-row>", empty(16384 - width) + "</table:table-row>") for r in rows]
        rows.append(row([empty(16384)], 1048576 - used[name]))
        return f"<table:table table:name={quoteattr(name)}>{cols}{''.join(rows)}</table:table>"

    used = {"9-A Notları": 8, "Devamsızlık": 5, "Yoklama": 4}

    grades = [row([s(TITLE, "bold", extra=' table:number-columns-spanned="8" table:number-rows-spanned="1"'),
                   '<table:covered-table-cell table:number-columns-repeated="7"/>']),
              row([s(h, "bold") for h in GRADE_HEADERS])]
    for no, (name, e1, e2, avg, date, attend, result) in enumerate(STUDENTS, 1):
        r = no + 2
        day = datetime.date.fromisoformat(date).strftime("%d.%m.%Y")
        grades.append(row([
            n(no), s(name), n(e1), empty() if e2 is None else n(e2),
            n(avg, f"{avg:.2f}".replace(".", ","), "dec", extra=formula(f"AVERAGE([.C{r}:.D{r}])")),
            cell(f'office:value-type="date" office:date-value="{date}"', day, "date"),
            n(attend, f"%{round(attend * 100)}", "pct", "percentage"),
            cell(f'office:value-type="string" office:string-value="{result}"', result,
                 extra=formula(f'IF([.E{r}]>=50;"Geçti";"Kaldı")')),
        ]))
    grades.append(row([empty(), s("Sınıf Ortalaması", "bold"), empty(2),
                       n(CLASS_AVERAGE, "69,50", "dec", extra=formula("AVERAGE([.E3:.E7])")), empty(3)]))

    absences = [row([s(h, "bold") for h in ["Öğrenci", "Devamsız Gün", "Mazeretli"]])]
    for name, days, excused in ABSENCES:
        flag = "true" if excused else "false"
        absences.append(row([s(name), n(days), cell(
            f'office:value-type="boolean" office:boolean-value="{flag}"',
            "DOĞRU" if excused else "YANLIŞ")]))
    absences.append(row([s("Toplam"), n(ABSENCE_TOTAL, extra=formula("SUM([.B2:.B4])")), empty()]))

    roll = [row([s(h, "bold") for h in ROLL_HEADERS]),
            row([s("Deneme Çağlar"), s("Var", repeat=3)]),
            row([s("Tatil", repeat=4)], 2)]

    def column_style(name, cm):
        return (f'<style:style style:name="{name}" style:family="table-column">'
                f'<style:table-column-properties style:column-width="{cm}cm"/></style:style>')

    def cell_style(name, extra, inner=""):
        return f'<style:style style:name="{name}" style:family="table-cell"{extra}>{inner}</style:style>'

    auto = (column_style("narrow", 2) + column_style("wide", 5) + column_style("mid", 3)
            + '<number:number-style style:name="N2"><number:number number:decimal-places="2" '
              'number:min-integer-digits="1"/></number:number-style>'
            + '<number:date-style style:name="N3"><number:day number:style="long"/><number:text>.</number:text>'
              '<number:month number:style="long"/><number:text>.</number:text>'
              '<number:year number:style="long"/></number:date-style>'
            + '<number:percentage-style style:name="N4"><number:text>%</number:text>'
              '<number:number number:decimal-places="0" number:min-integer-digits="1"/></number:percentage-style>'
            + cell_style("bold", "", '<style:text-properties fo:font-weight="bold"/>')
            + cell_style("dec", ' style:data-style-name="N2"')
            + cell_style("date", ' style:data-style-name="N3"')
            + cell_style("pct", ' style:data-style-name="N4"'))

    tables = (table("9-A Notları", ["narrow", "wide", "narrow", "narrow", "mid", "mid", "mid", "narrow"], grades, 8)
              + table("Devamsızlık", ["wide", "mid", "mid"], absences, 3)
              + table("Yoklama", ["wide", "mid", "mid", "mid"], roll, 4))
    content = (XML + f'<office:document-content {ODS_NS} office:version="1.3">'
               f"<office:automatic-styles>{auto}</office:automatic-styles>"
               f"<office:body><office:spreadsheet>{tables}</office:spreadsheet></office:body>"
               "</office:document-content>")
    styles = XML + f'<office:document-styles {ODS_NS} office:version="1.3"/>'
    meta = (XML + f'<office:document-meta {ODS_NS} office:version="1.3"><office:meta>'
            "<meta:generator>fixtures</meta:generator></office:meta></office:document-meta>")
    mime = "application/vnd.oasis.opendocument.spreadsheet"
    entries = "".join(
        f'<manifest:file-entry manifest:full-path="{p}" manifest:media-type="{t}"/>'
        for p, t in [("/", mime), ("content.xml", "text/xml"), ("styles.xml", "text/xml"), ("meta.xml", "text/xml")])
    manifest = (XML + '<manifest:manifest xmlns:manifest="urn:oasis:names:tc:opendocument:xmlns:manifest:1.0" '
                f'manifest:version="1.3">{entries}</manifest:manifest>')
    write_zip("sinif-listesi.ods", [
        ("mimetype", mime), ("content.xml", content), ("styles.xml", styles),
        ("meta.xml", meta), ("META-INF/manifest.xml", manifest)], stored=("mimetype",))


# ---------------------------------------------------------------- docx

def make_docx():
    ns = ('xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" '
          'xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"')

    def run(text, props=""):
        props = f"<w:rPr>{props}</w:rPr>" if props else ""
        return f'<w:r>{props}<w:t xml:space="preserve">{escape(text)}</w:t></w:r>'

    def para(*runs, style="", num=0):
        p = f'<w:pStyle w:val="{style}"/>' if style else ""
        if num:
            p += f'<w:numPr><w:ilvl w:val="0"/><w:numId w:val="{num}"/></w:numPr>'
        return f"<w:p>{'<w:pPr>' + p + '</w:pPr>' if p else ''}{''.join(runs)}</w:p>"

    def table(rows):
        grid = "".join('<w:gridCol w:w="3000"/>' for _ in rows[0])
        out = f'<w:tbl><w:tblPr><w:tblStyle w:val="TableGrid"/><w:tblW w:w="0" w:type="auto"/></w:tblPr><w:tblGrid>{grid}</w:tblGrid>'
        for i, row in enumerate(rows):
            cells = "".join('<w:tc><w:tcPr><w:tcW w:w="3000" w:type="dxa"/></w:tcPr>'
                            + para(run(c, "<w:b/>" if i == 0 else "")) + "</w:tc>" for c in row)
            out += f"<w:tr>{cells}</w:tr>"
        return out + "</w:tbl>"

    body = "".join([
        para(run("Öğretmenler Kurulu Toplantı Tutanağı"), style="Heading1"),
        para(run("Toplantı "), run("15.09.2026", "<w:b/>"), run(" tarihinde "),
             run(SCHOOL, "<w:i/>"), run(" öğretmenler odasında yapılmıştır.")),
        para(run("Gündem Maddeleri"), style="Heading2"),
        para(run("Ders programının görüşülmesi"), style="ListParagraph", num=1),
        para(run("Sınav takviminin belirlenmesi"), style="ListParagraph", num=1),
        para(run("Gezi & etkinlik planı <taslak>"), style="ListParagraph", num=1),
        para(run("Katılımcılar"), style="Heading2"),
        table([["Ad Soyad", "Görev", "İmza Durumu"],
               ["Deneme Çağlar", "Müdür Yardımcısı", "İmzaladı"],
               ["Test Şahin", "Öğretmen", "İmzaladı"],
               ["Örnek Işık", "Öğretmen", ""]]),
        para(run("Kara"), run("rlar"), style="Heading2"),  # one word split over two runs
        para(run("Birinci sınav kasım ayında yapılacaktır."), style="ListParagraph", num=2),
        para(run("Gezi için veli izni alınacaktır."), style="ListParagraph", num=2),
        para(run("Türkçe harf denemesi: ğüşıöçİ ĞÜŞÖÇI")),
        para(run("Yazman:"), "<w:r><w:tab/></w:r>", run("Numune İnci"), "<w:r><w:br/></w:r>", run("Ek: yoktur.")),
    ])
    sect = ('<w:sectPr><w:headerReference w:type="default" r:id="rId3"/>'
            '<w:footerReference w:type="default" r:id="rId4"/>'
            '<w:pgSz w:w="11906" w:h="16838"/>'
            '<w:pgMar w:top="1417" w:right="1417" w:bottom="1417" w:left="1417" w:header="708" w:footer="708" w:gutter="0"/>'
            "</w:sectPr>")
    document = XML + f"<w:document {ns}><w:body>{body}{sect}</w:body></w:document>"
    header = XML + f"<w:hdr {ns}>{para(run('Sentetik Örnek Belge'))}</w:hdr>"
    footer = (XML + f"<w:ftr {ns}>"
              + para(run(SCHOOL + " - Sayfa "), f'<w:fldSimple w:instr=" PAGE ">{run("1")}</w:fldSimple>')
              + "</w:ftr>")

    def style(sid, name, extra=""):
        default = ' w:default="1"' if sid == "Normal" else ""
        return f'<w:style w:type="paragraph"{default} w:styleId="{sid}"><w:name w:val="{name}"/>{extra}</w:style>'

    def heading(level, size):
        return style(f"Heading{level}", f"heading {level}",
                     f'<w:basedOn w:val="Normal"/><w:pPr><w:outlineLvl w:val="{level - 1}"/></w:pPr>'
                     f'<w:rPr><w:b/><w:sz w:val="{size}"/></w:rPr>')

    styles = (XML + f"<w:styles {ns}>" + style("Normal", "Normal") + heading(1, 32) + heading(2, 26)
              + style("ListParagraph", "List Paragraph", '<w:basedOn w:val="Normal"/>')
              + '<w:style w:type="table" w:styleId="TableGrid"><w:name w:val="Table Grid"/><w:tblPr><w:tblBorders>'
              + "".join(f'<w:{e} w:val="single" w:sz="4" w:space="0" w:color="000000"/>'
                        for e in ["top", "left", "bottom", "right", "insideH", "insideV"])
              + "</w:tblBorders></w:tblPr></w:style></w:styles>")

    def abstract(i, fmt, text):
        return (f'<w:abstractNum w:abstractNumId="{i}"><w:lvl w:ilvl="0"><w:start w:val="1"/>'
                f'<w:numFmt w:val="{fmt}"/><w:lvlText w:val="{text}"/>'
                '<w:pPr><w:ind w:left="720" w:hanging="360"/></w:pPr></w:lvl></w:abstractNum>')

    numbering = (XML + f"<w:numbering {ns}>" + abstract(0, "bullet", "•") + abstract(1, "decimal", "%1.")
                 + '<w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>'
                 + '<w:num w:numId="2"><w:abstractNumId w:val="1"/></w:num></w:numbering>')

    wp = "officedocument.wordprocessingml."
    names = [("document", "document.main"), ("styles", "styles"), ("numbering", "numbering"),
             ("header1", "header"), ("footer1", "footer")]
    overrides = [(f"word/{p}.xml", wp + t) for p, t in names] + [CORE_TYPE]
    write_zip("tutanak.docx", [
        ("[Content_Types].xml", content_types(overrides)),
        ("_rels/.rels", relationships([("rId1", "officeDocument", "word/document.xml"),
                                       ("rId2", "core", "docProps/core.xml")])),
        ("docProps/core.xml", core_props("Öğretmenler Kurulu Toplantı Tutanağı")),
        ("word/document.xml", document),
        ("word/_rels/document.xml.rels", relationships(
            [("rId1", "styles", "styles.xml"), ("rId2", "numbering", "numbering.xml"),
             ("rId3", "header", "header1.xml"), ("rId4", "footer", "footer1.xml")])),
        ("word/styles.xml", styles),
        ("word/numbering.xml", numbering),
        ("word/header1.xml", header),
        ("word/footer1.xml", footer),
    ])


# ---------------------------------------------------------------- pdf

PDF_PAGES = [
    ["Sentetik Örnek Belge",
     "Örnek Anadolu Lisesi (Sentetik) Duyurusu",
     "Türkçe harf denemesi: ğüşıöçİ ĞÜŞÖÇI",
     "Veli toplantısı 18.09.2026 günü saat 14.00'te yapılacaktır.",
     "Toplantı yeri: çok amaçlı salon."],
    ["İkinci sayfa",
     "Öğrenci listesi: Deneme Çağlar, Test Şahin, Örnek Işık.",
     "Bu belgedeki kişi ve kurumlar uydurmadır."],
]
SCAN_LINES = ["TARANMIŞ ÖRNEK BELGE",
              "Sentetik Örnek Kurum",
              "İzin dilekçesi: Deneme Çağlar",
              "Tarih: 21.09.2026"]

# Glyph names and Helvetica widths for the letters outside plain ASCII.
EXTRA = {"Ç": ("Ccedilla", 722), "Ö": ("Odieresis", 778), "Ü": ("Udieresis", 722),
         "Ğ": ("Gbreve", 778), "İ": ("Idotaccent", 278), "Ş": ("Scedilla", 667),
         "ç": ("ccedilla", 500), "ö": ("odieresis", 556), "ü": ("udieresis", 556),
         "ğ": ("gbreve", 556), "ı": ("dotlessi", 278), "ş": ("scedilla", 500)}
ASCII_WIDTHS = [
    278, 278, 355, 556, 556, 889, 667, 191, 333, 333, 389, 584, 278, 333, 278, 278,
    556, 556, 556, 556, 556, 556, 556, 556, 556, 556, 278, 278, 584, 584, 584, 556,
    1015, 667, 667, 722, 722, 667, 611, 778, 722, 278, 500, 667, 556, 833, 722, 778,
    667, 778, 722, 667, 611, 722, 667, 944, 667, 667, 611, 278, 278, 278, 469, 556,
    333, 556, 556, 500, 556, 556, 278, 556, 556, 222, 222, 500, 222, 833, 556, 556,
    556, 556, 333, 500, 278, 556, 500, 722, 500, 500, 500, 334, 260, 334, 584]


def write_pdf(name, objects, title):
    """`objects` are numbered from 1; object 1 must be the catalog."""
    objects = objects + [b"<< /Title " + pdf_text(title) + b" /Producer (fixtures) >>"]
    out = bytearray(b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n")
    offsets = []
    for i, body in enumerate(objects, 1):
        offsets.append(len(out))
        out += b"%d 0 obj\n" % i + body + b"\nendobj\n"
    xref = len(out)
    out += b"xref\n0 %d\n0000000000 65535 f \n" % (len(objects) + 1)
    out += b"".join(b"%010d 00000 n \n" % o for o in offsets)
    out += b"trailer\n<< /Size %d /Root 1 0 R /Info %d 0 R >>\n" % (len(objects) + 1, len(objects))
    out += b"startxref\n%d\n%%%%EOF\n" % xref
    (HERE / name).write_bytes(out)


def pdf_text(text):
    return b"<" + ("\ufeff" + text).encode("utf-16-be").hex().upper().encode() + b">"


def stream(data, extra=b""):
    return b"<< /Length %d%s >>\nstream\n%s\nendstream" % (len(data), extra, data)


def make_text_pdf():
    # ASCII keeps its own code; the Turkish letters take codes from 128 up.
    codes = {chr(c): c for c in range(32, 127)}
    codes.update({ch: 128 + i for i, ch in enumerate(EXTRA)})
    widths = ASCII_WIDTHS + [0] + [w for _, w in EXTRA.values()]
    differences = " ".join("/" + glyph for glyph, _ in EXTRA.values())

    pairs = "".join(f"<{code:02X}> <{ord(ch):04X}>\n" for ch, code in codes.items())
    chunks = pairs.splitlines()
    blocks = "".join(
        f"{len(chunks[i:i + 100])} beginbfchar\n" + "\n".join(chunks[i:i + 100]) + "\nendbfchar\n"
        for i in range(0, len(chunks), 100))
    cmap = ("/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n"
            "/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n"
            "/CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n"
            "1 begincodespacerange\n<00> <FF>\nendcodespacerange\n"
            f"{blocks}endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n")

    # 1 catalog, 2 pages, 3 font, 4 cmap, then (page, contents) pairs
    font = (f"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /FirstChar 32 /LastChar {31 + len(widths)} "
            f"/Widths [{' '.join(map(str, widths))}] "
            f"/Encoding << /Type /Encoding /BaseEncoding /WinAnsiEncoding /Differences [128 {differences}] >> "
            "/ToUnicode 4 0 R >>").encode()
    kids = " ".join(f"{5 + 2 * i} 0 R" for i in range(len(PDF_PAGES)))
    objects = [b"<< /Type /Catalog /Pages 2 0 R >>",
               f"<< /Type /Pages /Kids [{kids}] /Count {len(PDF_PAGES)} >>".encode(),
               font, stream(cmap.encode("ascii"))]
    for i, lines in enumerate(PDF_PAGES):
        ops = "".join(
            f"BT /F1 12 Tf 72 {770 - 24 * j} Td <{bytes(codes[c] for c in line).hex().upper()}> Tj ET\n"
            for j, line in enumerate(lines))
        objects.append(f"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] "
                       f"/Resources << /Font << /F1 3 0 R >> >> /Contents {6 + 2 * i} 0 R >>".encode())
        objects.append(stream(ops.encode("ascii")))
    write_pdf("duyuru.pdf", objects, "Sentetik Duyuru")


def make_scanned_pdf():
    from PIL import Image, ImageDraw, ImageFont

    for name in ("arial.ttf", "DejaVuSans.ttf"):
        try:
            font = ImageFont.truetype(name, 44)
            break
        except OSError:
            continue
    else:
        raise SystemExit("Arial or DejaVu Sans is needed for tarama.pdf")
    image = Image.new("L", (1240, 1754), 255)
    draw = ImageDraw.Draw(image)
    for i, line in enumerate(SCAN_LINES):
        draw.text((150, 180 + 90 * i), line, font=font, fill=0)
    data = zlib.compress(image.tobytes(), 9)
    objects = [
        b"<< /Type /Catalog /Pages 2 0 R >>",
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] "
        b"/Resources << /XObject << /Im0 5 0 R >> >> /Contents 4 0 R >>",
        stream(b"q 595 0 0 842 0 0 cm /Im0 Do Q"),
        stream(data, b" /Type /XObject /Subtype /Image /Width 1240 /Height 1754 "
                     b"/ColorSpace /DeviceGray /BitsPerComponent 8 /Filter /FlateDecode"),
    ]
    write_pdf("tarama.pdf", objects, "Sentetik Tarama")


if __name__ == "__main__":
    make_xlsx()
    make_ods()
    make_docx()
    make_text_pdf()
    make_scanned_pdf()
