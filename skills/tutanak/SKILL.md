---
name: tutanak
description: "Bir olayı, durumu, teslimi veya tespiti olduğu gibi kayda geçiren ve orada bulunanların imzaladığı tutanak (ör. hasar, devir teslim, devamsızlık, sayım, olay tespiti). Gündemli toplantı ve kurul kararları için toplanti-karar; makama yazılan yazı için resmi-yazi veya dilekce kullanılır."
---

# Tutanak

Tutanak için genel, tek bir biçim yönetmeliği doğrulanmadı; aşağıdakiler yerleşik uygulamadır. Tarihin metnin sonunda yer alabilmesi ve imza sırası, Resmî Yazışmalarda Uygulanacak Usul ve Esaslar Hakkında Yönetmelik m.12/4 ve m.17'ye dayanır (https://www.mevzuat.gov.tr/MevzuatMetin/21.5.2646.pdf, kontrol tarihi 25.12.2026).
Disiplin soruşturması, sınav, ihale, sayım gibi alanlarda özel form ve usul olabilir: "Bu, kurumunuzun ve ilgili mevzuatın kuralına bağlıdır; amirinize danışın" de.

## Her zaman
- Yalnızca kullanıcının anlattığı olguları yaz. Olay, saat, ad, miktar, söz veya neden uydurma; eksik yere `[ ... ]` koy ve sor.
- Yorum, suçlama, tahmin yazma ("kasten kırdı" değil, "camın kırık olduğu görülmüştür"). Başkasının söylediğini "... olduğunu beyan etmiştir" diye ayır. Görmediğini görmüş gibi yazma.
- `[[TCKN_1_c3fa]]` gibi kodları harfi harfine kopyala. Gerekmeyen kişisel veriyi, özellikle sağlık bilgisini yazma.
- Taslaktır: imza, e-imza, mühür, doğrulama kodu ekleme. İmzaları ilgililer kendileri atar.
- Geçmişteki olay için tutanağın düzenlendiği tarihi olayın tarihiymiş gibi yazma; geriye tarih atma.

## Sor (yalnızca eksik olanı)
1. Ne tutanağı ve hangi kurum/birim?
2. Olayın/tespitin tarihi, saati ve yeri.
3. Ne oldu veya ne teslim edildi (madde, adet, seri no, durum)?
4. Kimler hazır bulundu (ad-soyad, unvan)? İmzadan kaçınan veya görüşü farklı olan var mı?
5. Ekler (fotoğraf, liste) var mı, kaç nüsha olacak?

## Biçim (sırayla)
1. Kurum adı ve birim (ortada), altında `... TUTANAĞI` başlığı.
2. Giriş ve olgular: tarih, saat, yer, kimlerin hazır olduğu, ne görüldüğü/yapıldığı; olayları zaman sırasıyla yaz.
3. Devir teslim veya sayımda tablo: Sıra, Malzeme, Adet, Seri No, Durum.
4. Kapanış: `İşbu tutanak ... nüsha olarak düzenlenmiş, okunarak imza altına alınmıştır.` (yalnızca kullanıcı nüsha sayısını söylediyse sayı yaz.)
5. Düzenlenme tarihi (metnin sonunda olabilir).
6. İmza bölümü: her kişi için `Ad SOYAD`, `Unvan`, boş imza yeri. İki imzacıda üst unvan sağda; ikiden çoksa en üst unvan en solda, unvan sırasıyla sağa. Devir teslimde `Teslim Eden` ve `Teslim Alan`.
7. İmzadan kaçınan varsa sebebiyle birlikte ayrı bir cümleyle belirtilmesi yaygın uygulamadır; hazır bulunanlar imzalar. Ekler `Ek:` altında.

Birden çok sayfada her sayfayı imzalamak veya paraflamak uygundur (yönetmelikte rapor ve benzeri belgeler için m.17/12).

## Word aracıyla
`word_create`: başlık `paragraph` `center` (kalın için `"text": [{"text": "...", "bold": true}]`); metin `justify`; madde sıralaması `list`; devir teslim için `table` `header: true` (başlık satırı her sayfada yinelenir); imza bölümü için sütunları kişiler olan kenarlıksız bir `table` (`borders: false`, `column_align` `center`; satırlar: ad-soyad, unvan, imza). Birden çok sayfada `page_numbers: {"total": true, "align": "right"}`. Metinde `first_line_indent_cm: 1.25`, sayfa sonu `page_break`. Sayfa altı paraf alanı ve logo eklenemez. Var olan dosyada `word_read` ile bak; `word_edit` ile paragraf veya hücre değiştir, `insert_rows` ile tabloya satır, `insert_table` ile tablo ekle. Araç birleştirilmiş hücreli veya iç tablolu satırı reddederse kullanıcıya söyle.

## Kısa örnek (uydurma veriler)
```
                         ÖRNEK ORTAOKULU MÜDÜRLÜĞÜ
                               HASAR TUTANAĞI

     03.03.2027 günü saat 10.15'te okulumuzun 2. kat koridorundaki bir pencere camının kırık
olduğu aşağıda imzası bulunanlarca görülmüştür. Kırılma anına tanık olan kimse bulunmadığı
belirtilmiştir. Camın değiştirilmesine kadar alan şeritle kapatılmıştır.
     İşbu tutanak okunarak imza altına alınmıştır. 03.03.2027

      [ ... ]                         Ali ÖRNEK
      Nöbetçi Öğretmen                Müdür Yardımcısı
      İmza                            İmza
```

## Sık yapılan hatalar
Saat veya yeri yazmamak; yorum ve suçlama; hazır bulunmayanı imzacı yapmak; miktarları yazmadan "malzemeler teslim edildi" demek; boş satır bırakıp sonradan ekleme yapılabilir hâlde imzaya sunmak.

## Kaydetmeden önce
- [ ] Tarih, saat, yer, hazır bulunanlar ve imza yerleri var mı?
- [ ] Yalnızca gözlenen ve beyan edilen olgular mı yazıldı, ayrım açık mı?
- [ ] Sayılar, adetler, ekler tutarlı mı?
- [ ] Boşluklar kullanıcıya listelendi mi; kişisel veri kodları aynen mi?
