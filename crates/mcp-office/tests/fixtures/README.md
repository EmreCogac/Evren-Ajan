# Office fixtures

Synthetic test files. Every person and institution is invented; no file holds a TC kimlik
number, an IBAN, an author name or a local path. Rebuild with `python generate.py`
(standard library; `tarama.pdf` also needs Pillow and Arial or DejaVu Sans).
The generator is hand-written XML and PDF, not output of Excel, Word or LibreOffice.

## sinif-listesi.xlsx and sinif-listesi.ods

Same cells in both. Three sheets, in order. Cells not listed are empty.

### `9-A Notları`

- `A1:H1` merged, bold: `Örnek Anadolu Lisesi (Sentetik) - 9/A Not Çizelgesi`
- Row 2, bold headers: Sıra No, Öğrenci Adı, 1. Sınav, 2. Sınav, Ortalama, Kayıt Tarihi,
  Devam Oranı, Durum

| Row | A | B | C | D | E | F (date) | G (percent) | H |
|---|---|---|---|---|---|---|---|---|
| 3 | 1 | Deneme Çağlar | 80 | 90 | 85 | 2026-09-14 | 0.95 | Geçti |
| 4 | 2 | Test Şahin | 65 | 70 | 67.5 | 2026-09-14 | 1 | Geçti |
| 5 | 3 | Örnek Işık | 55 | (empty) | 55 | 2026-09-15 | 0.9 | Geçti |
| 6 | 4 | Numune İnci | 40 | 45 | 42.5 | 2026-09-16 | 0.8 | Kaldı |
| 7 | 5 | Kurgu Öztürk | 100 | 95 | 97.5 | 2026-09-17 | 1 | Geçti |

- `B8` bold `Sınıf Ortalaması`, `E8` = 69.5
- Formulas with cached values: `E3:E7` `AVERAGE(Cn:Dn)`, `H3:H7` `IF(En>=50,"Geçti","Kaldı")`
  (string result), `E8` `AVERAGE(E3:E7)`. ODS stores them as `of:=AVERAGE([.C3:.D3])`.
- Formats: E `0.00`, F `dd.mm.yyyy` (xlsx serial numbers), G `0%`
- Column widths, xlsx characters: 9, 24, 10, 10, 11, 14, 13, 10. ODS: 2, 5, 2, 2, 3, 3, 3, 2 cm.

### `Devamsızlık`

Bold headers `Öğrenci`, `Devamsız Gün`, `Mazeretli`; then (Deneme Çağlar, 2, TRUE),
(Test Şahin, 0, FALSE), (Numune İnci, 9, FALSE); row 5 `Toplam`, `B5` = 11 with `SUM(B2:B4)`.
In xlsx, `A5` is an inline string; the other texts are shared strings.

### `Yoklama`

- Row 1, bold: Öğrenci, Pazartesi, Salı, Çarşamba
- Row 2: Deneme Çağlar, Var, Var, Var
- Rows 3 and 4: Tatil in all four columns

ODS writes the three `Var` as one cell with `number-columns-repeated="3"` and rows 3-4 as one
row with `number-rows-repeated="2"`. As LibreOffice does, every ODS sheet is padded with
empty repeats to 16384 columns and 1048576 rows: a reader must not expand those.

## tutanak.docx

Header: `Sentetik Örnek Belge`. Footer: `Örnek Anadolu Lisesi (Sentetik) - Sayfa ` followed by
a `PAGE` field whose cached text is `1`. Body, in order:

1. Heading 1: `Öğretmenler Kurulu Toplantı Tutanağı`
2. Normal, five runs (the date bold, the school italic): `Toplantı 15.09.2026 tarihinde Örnek
   Anadolu Lisesi (Sentetik) öğretmenler odasında yapılmıştır.`
3. Heading 2: `Gündem Maddeleri`
4. Bulleted list (`numId` 1): `Ders programının görüşülmesi`, `Sınav takviminin belirlenmesi`,
   `Gezi & etkinlik planı <taslak>`
5. Heading 2: `Katılımcılar`
6. Table, bold first row: `Ad Soyad | Görev | İmza Durumu`,
   `Deneme Çağlar | Müdür Yardımcısı | İmzaladı`, `Test Şahin | Öğretmen | İmzaladı`,
   `Örnek Işık | Öğretmen | (empty)`
7. Heading 2: `Kararlar` (split into runs `Kara` + `rlar`)
8. Numbered list (`numId` 2): `Birinci sınav kasım ayında yapılacaktır.`,
   `Gezi için veli izni alınacaktır.`
9. Normal: `Türkçe harf denemesi: ğüşıöçİ ĞÜŞÖÇI`
10. Normal: `Yazman:`, a tab, `Numune İnci`, a line break, `Ek: yoktur.`

## duyuru.pdf

Two A4 pages with a text layer. Helvetica is not embedded; a ToUnicode map covers the
Turkish letters. One text object per line.

Page 1:

```
Sentetik Örnek Belge
Örnek Anadolu Lisesi (Sentetik) Duyurusu
Türkçe harf denemesi: ğüşıöçİ ĞÜŞÖÇI
Veli toplantısı 18.09.2026 günü saat 14.00'te yapılacaktır.
Toplantı yeri: çok amaçlı salon.
```

Page 2:

```
İkinci sayfa
Öğrenci listesi: Deneme Çağlar, Test Şahin, Örnek Işık.
Bu belgedeki kişi ve kurumlar uydurmadır.
```

## tarama.pdf

One A4 page holding only a 1240x1754 grayscale image (150 dpi): no font, no text layer.
The image shows, for OCR:

```
TARANMIŞ ÖRNEK BELGE
Sentetik Örnek Kurum
İzin dilekçesi: Deneme Çağlar
Tarih: 21.09.2026
```
