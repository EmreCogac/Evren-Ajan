# Ekran yardımcısı araştırması (T7.7): Pardus / Linux, AT-SPI2

**Sonuç: Devam edilebilir, ama Windows'takinden de dar kapsamla; ilk sürüm yalnız okuma olsun.**
Başka programın penceresi `unsafe` yazmadan okunabiliyor, düğmesine basılabiliyor ve metin yazılabiliyor;
eylemler odağı değiştirmiyor. Buna karşılık **GTK4 şifre alanının içeriği isteyene açık okunuyor**, program
kendi adını ve ağacını uydurabiliyor, AT-SPI'de izin kapısı ve varsayılan zaman aşımı yok.

Deneme: 2026-12-29, GitHub koşucuları (Ubuntu 24.04) içinde `debian:bookworm` (Pardus 23 tabanı: GTK 3.24.38,
GTK 4.8, LibreOffice 7.4) ve `debian:trixie` (Pardus 25 tabanı: GTK 4.18, LibreOffice 26.8). Ekranlar:
Xvfb+openbox (X11), sway ve mutter (başsız Wayland). Programlar: GTK3, GTK4, Qt6, Java Swing, LibreOffice.
**Gerçek Pardus, XFCE oturumu, GNOME Shell ve gerçek giriş aygıtı kullanılmadı.**

Çalıştırmalar: `52607491979` (1. tur), `52611005840` (2. tur). Kod `task/T7.7-trial` dalındadır, birleştirilmez.
Aşağıda **(D)** denendi, **(K: kaynak)** okundu, **(?)** bilinmiyor demektir.

## Ölçümler

| Konu | Sonuç (D) |
|---|---|
| Okuma, X11 / sway / mutter | Üçünde de GTK3, GTK4, Qt ağacı okundu; 13–23 öğe 20–60 ms (küçük pencereler) |
| Basma ve yazma | GTK3, GTK4, Qt, Java'da basma ve yazma, Writer'da yazma çalıştı (en çok 2 ms civarı) |
| Odak | `DoAction` ve metin yazma **odağı değiştirmedi** (X11, sway). mutter'de odak ölçülemedi (?) |
| `GrabFocus` | X11'de pencereyi öne getirdi; sway'de getirmedi; GTK4'te "desteklenmiyor" |
| GTK3 / Java şifre alanı | Rol "password text"; metin yalnızca ● (uzunluk kadar). GTK3'te üstüne yazılabildi |
| **GTK4 `PasswordEntry`** | `GetText(0,-1)` boş, ama **`GetText(0, uzunluk)` şifreyi açık döndürdü** (4.8 ve 4.18) |
| GTK4 gizli düz kutu | Şifre olduğu **hiç belli değil** (rol Text); aynı yolla açık okundu |
| Qt şifre alanı | `GetRole` PasswordText; **rol adı "text"**. Metin boş, uzunluk görünüyor |
| GTK4 sıradan kutu | `GetText(0,-1)` hep boş döndü; uzunluk vererek okunuyor |
| "Şifreyi göster" benzeri kutu | GTK3, GTK4 ve Qt'de olduğu gibi okunuyor |
| Writer, 300 paragraf | **Yalnızca görünen 28–29 paragraf** ağaçta |
| Calc sayfası | Trixie: 2 147 483 647 alt öğe bildiriyor, hepsini isteme reddediliyor. Bookworm: 5 sn'de yanıtsız |
| GTK3 tablo, Qt liste | 1000 satırın hepsi ağaçta |
| Kaldırılmış düğme | Eski başvuruyla basma **"başarılı" döndü ve programın işlevi çalıştı** |
| `dialog.run()` açan GTK3 düğmesi | AT-SPI ile basınca program kutu kapanana dek **AT-SPI'ye yanıt vermedi** |
| Aynı kutu klavyeyle / `show()` ile | Okundu ve "OK" basıldı |
| Qt iletişim kutusu | Basma hemen döndü; hemen yapılan okumada kutu yoktu, 5 sn sonrakinde vardı (neden ?) |
| Takılan program (SIGSTOP) | Süre sınırı yoksa okuma 30 sn'de dönmedi; 5 sn sınırla yalnız o program atlandı |
| Ekran konumu | X11'de gerçek; Wayland'da pencere köşesi (0,0); Java (-1,-1). Hedef eşleştirmeye yetmez |
| Java (Swing) | Köprü (`java-atk-wrapper`) açık belirtilmezse **hiç görünmüyor** |

## Açma ve varsayılan durum

- Debian'da `toolkit-accessibility` varsayılanı `false` **(D)**. Pardus 23 ve 25'in GNOME ve XFCE ayar
  paketlerinde bunu değiştiren satır yok **(K: depo.pardus.org.tr paketleri)**. Gerçek kurulum (?).
- Kapalıyken de GTK3 ve GTK4 ağaçlarını yayımladı; **Qt yayımlamadı**. Sonradan açınca trixie'de
  (Qt 6.9) yeniden başlatmadan göründü, bookworm'da (Qt 6.4) 3 sn içinde görünmedi **(D)**.
- Açan: aynı kullanıcının **herhangi bir programı** (`org.a11y.Status.IsEnabled`); yönetici hakkı ve onay
  istenmiyor, ayar kalıcı yazılıyor **(D; K: `at-spi-bus-launcher.c`)**. Yönetici kilidi (dconf lock) (?).
- Masaüstleri: Pardus 23 ve 25'te hem XFCE hem GNOME sürümü var; GNOME paketi `orca` da kuruyor **(K: paket
  listeleri)**. XFCE X11'dir; GNOME'da hangi oturumun (Wayland/X11) varsayılan açıldığı (?).

## Programı güvenle tanıma

| Durum | Sonuç |
|---|---|
| Sağlam yol | Veri yolunun verdiği PID → `/proc/PID/exe` **(D)**. Ad, komut satırı ve pencere başlığı uydurulabilir |
| Sahte program | Kendine "LibreOffice Writer" dedi, `soffice.bin` adlı Python kopyasıyla çalıştı **(D)** |
| **Ağaç ödünç alma** | Başka programın penceresini kendi alt öğesi gibi listeledi; "Kaydet" gerçek programda çalıştı **(D)** |
| Bozuk başvuru | Boş veri yolu adlı tek alt öğe `atspi-common`'ı **çökertti (panic)**; tüm okuma durdu **(D)** |
| Yorumlayıcılar | exe `python3` ya da `java`; hangi program olduğu exe'den anlaşılmaz **(D)** |
| Flatpak | exe **`/usr/bin/xdg-dbus-proxy`**; kimlik `/proc/PID/root/.flatpak-info` içinden okunabildi **(D)** |
| Snap | exe `/snap/<ad>/<sürüm>/usr/bin/...` **(D)**; koşucuda veri yoluna kaydolduğu görülmedi (neden ?) |
| Başka kullanıcı | Veri yoluna bağlanamadı, programı da okunamadı **(D)** |
| root programı | Veri yoluna **bağlanabiliyor**; kullanıcı süreci exe'sini okuyamıyor → yasak sayılmalı **(D)** |

Aynı kullanıcıdaki her program zaten her ağacı okuyabilir; bizim izin listemiz yalnız **bizim** ajanımızı bağlar.

## Wayland, portallar ve durdurma

- AT-SPI Wayland'a değil D-Bus'a dayanır; X11 ile aynı çalıştı **(D)**. Ekran görüntüsü ve portal gerekmedi.
- Girdi taklidi AT-SPI'den ayrıdır. mutter sanal klavye protokolünü desteklemiyor **(D)**; sway'de `wtype`
  çalıştı ama metin ulaşmadı (neden ?). İlk sürüm girdi taklidi kullanmasın.
- mutter'ın özel `org.gnome.Mutter.RemoteDesktop` arayüzü **onaysız** fare hareketi ekledi **(D)**.
- `RemoteDesktop` portalı kullanıcı onay kutusu ister; `InputCapture` da öyle ve pasif izleme değil, ekran
  kenarı engeliyle girdiyi **devralma** içindir; `GlobalShortcuts` kısayolu kullanıcıya bağlatır **(K: portal XML)**.
  Hangi Pardus sürümünde hangisinin bulunduğu (?).
- **Durdurma, X11:** odakta olmayan ikinci bir istemci fare hareketini ve tuşu XInput2 ile gördü **(D)**.
- **Durdurma, GNOME Wayland:** `Mutter.IdleMonitor` boşta kalma süresini verdi, fare hareketi sıfırladı
  **(D, taklit girdi)**. Özel arayüzdür; Esc'i ayırt edemez.
- **Durdurma, her ortam (öneri, ?):** eylemler odağı almadığı için kendi "Durdur" penceremiz odakta kalabilir;
  Esc ve fare o pencerede her ekran sunucusunda yakalanır. Sınanmadı.

## Rust yolu

| Yol | Lisans | Değerlendirme |
|---|---|---|
| `atspi` 0.30.0 (+ `zbus` 5) | Apache-2.0 veya MIT | **Öneri.** Son sürüm 05.2026; 2022'den beri (Odilia projesi) |
| Yalnız `zbus` | MIT | Yedek; arayüzler elle yazılır, panic sorunu bizde çözülür |
| `xa11y` | MIT | Genç, az kullanım; denenmedi |
| `libatspi` (C bağlayıcıları) | — | `unsafe` / C bağımlılığı; denenmedi |

- Deneme programı `#![forbid(unsafe_code)]` ile derlendi; 78 crate, ayıklanmış ikili 4,5–4,7 MB (deneme kodu dahil).
- `atspi` crate'lerinde `unsafe` bloğu yok; `zbus` içinde 58 eşleşme var **(D: metin araması)**.
- Lisanslar MIT / Apache-2.0 ile uyumlu. `cargo audit`: hata yok, **3 "bakımsız" uyarısı** (`zbus_names`,
  `zvariant`, `zvariant_derive`; RUSTSEC-2026-0370/71/72). `zbus` 6'ya geçiş `atspi` sürümünü bekler; eklemeden
  önce `cargo deny` ayarıyla birlikte yeniden bakılmalı. `atspi`'nin varsayılan `p2p` özelliği programlara
  doğrudan bağlanır **(K)**; kapatılmalı.
- `zbus` bağlantısında süre sınırı varsayılan olarak yok; `method_timeout` ile veriliyor **(D, K)**.

## T7.2 – T7.4 için anlamı

- **Mimari:** ayrı, öldürülebilen yardımcı süreç (hem takılma hem panic için) + her çağrıya süre + toplam süre.
- **T7.2 şifre:** yalnız `GetRole` kullanılsın (rol adı değil); PasswordText'te hiçbir metin / değer istenmesin.
  **GTK4 programlarında metin kutuları hiç okunmasın** (gizli düz kutu ayırt edilemiyor); araç takımı
  `attributes["toolkit"]` ile bilinir, ama program bunu uydurabilir. Bilinmiyorsa kutu okunmasın.
- **T7.2 sınırlar:** öğe, derinlik, alt öğe ve karakter sınırı; `ChildCount` önce sorulsun; menüler atlansın
  (LibreOffice menüleri 250 öğe sınırını tek başına doldurdu). Çıktı "eksik olabilir" desin.
- **T7.3:** tanıma yalnız exe yoluyla; `python`, `java`, `xdg-dbus-proxy`, okunamayan exe ve root süreçleri
  ilk sürümde yasak (Flatpak istenirse `.flatpak-info` ayrıca tasarlansın). Tarayıcılar yasak.
- **T7.3 ağaç:** kökün veri yolu adı dışındaki alt öğeye **hiç inilmesin ve basılmasın**. Gömülü içerik
  kullanan meşru programlar (web görünümü) bu yüzden eksik okunur.
- **T7.4:** onaydan sonra yeniden okunsun; hedefin `Showing` durumu, yolu, adı, rolü ve sahibi eşleşmeli.
  Süre aşımı "belirsiz sonuç"tur, tekrar denenmez. Konum eşleştirmede Wayland'da kullanılamaz.

## Riskler

- **Veri sızıntısı:** GTK4'te şifre; ayrıca maskelemenin tanımadığı her görünür metin.
- **Yanlış güven:** görünmeyen paragraflar, "başarılı" dönen eski düğme, GTK4'te boş görünen dolu kutu.
- **Sahtecilik:** aynı kullanıcıdaki zararlı program onay ekranındaki adı ve içeriği yanıltabilir.
- **Ayar değişikliği:** erişilebilirliği biz açarsak kalıcıdır ve tüm programları etkiler; kullanıcıya
  sorulmalı, kapatırken eski değer geri yazılmalı.

## Gerçek bir Pardus masaüstünde kalanlar

- XFCE ve GNOME (Wayland ve X11) oturumlarında aynı tablo; erişilebilirliğin ilk kurulumdaki durumu.
- Kurum programları (özellikle Java e-imza araçları), LibreOffice şifre kutuları, Orca ile birlikte çalışma.
- Büyük pencerede okuma süresi (yalnız küçük pencereler ölçüldü); gerçek fare ve Esc ile durdurma.
