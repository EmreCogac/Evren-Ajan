# T6.4 — SignPath Foundation başvuru hazırlığı

Bu belge bir hazırlık notudur; başvuruyu **proje sahibi** kendisi gönderir. Hiçbir hesap açılmadı, hiçbir şey gönderilmedi.
Koşullar 2026-12-29 tarihinde okunmuştur. Kaynaklar aşağıdadır. Koşullar değişebilir; göndermeden önce sayfayı yeniden kontrol et.
2026-12-30 güncellemesi yalnızca depo kanıtlarını yeniler (iş akışı, MSI/.deb tanımları, gizlilik beyanı, kurulum kılavuzu); koşul metni bu güncellemede yeniden okunmadı.

Not: Koşullar sayfasının özgün metniyle karşılaştırıldı (2026-12-29); aşağıdakiler özet çeviridir.

**En büyük engel:** İndirilip çalıştırılan programlardan "doğrulanabilir bir tanınırlık" isteniyor ve kimsenin bilmediği
projelerin imzalanamayacağı yazıyor. Yani ilk sürüm imzasız çıkıp biraz kullanıldıktan sonra başvurmak daha gerçekçi.

## 1. Koşullar ve bu depodaki durum

Durum: **Karşılanıyor** = kanıtı var; **Karşılanmıyor** = eksik; **Bilinemez** = bu depoya bakarak anlaşılamaz.

| # | Koşul (kaynak: terms) | Durum | Kanıt veya eksik |
|---|---|---|---|
| 1 | OSI onaylı lisans, tüm bileşenlerde; ticari çift lisans yok | Karşılanıyor (proje kodu) | `LICENSE` (MIT), `Cargo.toml` `license = "MIT"`. Bağımlılık lisansları `deny.toml` ile denetleniyor, ama `cargo deny` bu görevde çalıştırılmadı. |
| 2 | Kötü amaçlı yazılım veya istenmeyen program yok | Bilinemez | Statik bir kanıt yok. Tarama sonucu gerekir. |
| 3 | Sahibine veya ilgililerine ait tescilli kod yok; sistem kütüphaneleri serbest | Karşılanıyor (depo içeriği) | `reference/opencode` MIT lisanslı bir submodule'dür, kopyalanmaz (`NOTICE`). Sahibin başka kapalı kodu olup olmadığı bu depodan bilinemez. |
| 4 | Aktif olarak bakımı yapılıyor | Bilinemez | Commit geçmişi var (356 commit). Bakımın sürdüğü sahibin beyanıdır. |
| 5 | İmzalanacak biçimde sürümlenmiş (released) | **Karşılanmıyor** | `gh release list` boş; `git tag` boş. Henüz sürüm yok. |
| 6 | İşlevsellik indirme sayfasında veya mağaza girişinde belgeli | **Karşılanmıyor** | `README.md` artık ne yapabildiğini ve durumunu anlatıyor (bölüm "Neler yapabiliyor?"). İndirilebilir sürüm yok: `git tag` boş, `gh release list` çıktı vermedi. Kurulum adımları `docs/KILAVUZ.md` §2'de, sürüm çıkınca geçerli. |
| 7 | Ekip projenin kaynak deposunu yönetir; yalnızca kendi kaynaktan derlenen ikilileri imzalar | Karşılanıyor (büyük ölçüde) | Depo `EmreCogac/Evren-Ajan`, herkese açık. Yönetici yetkisi `EmreCogac`'ta. |
| 8 | Derleme CI'dan doğrulanabilir biçimde yapılır | **Kısmen** | `.github/workflows/release.yml` MSI ve `.deb` dosyalarını derler, `SHA256SUMS` yazar, kurulum testlerini çalıştırır, Sigstore kaynak belgesi (provenance) ekler ve taslak sürüm oluşturur. Bu bir kod imzası değildir. SignPath imza adımı yok; etiket ve sürüm yok; iş akışı bu güncellemede çalıştırılmadı. |
| 9 | Ekipteki tüm üyeler için çok faktörlü doğrulama (MFA) | Bilinemez | Ekipte iki hesap var: biri yönetici, biri yazma yetkili. MFA ayarı yalnızca GitHub hesap ayarlarında görülür. |
| 10 | Roller tanımlı: Yazarlar, Gözden geçirenler, Onaylayanlar | **Karşılanmıyor** | Yazılı rol tanımı yok. Commit'lerin 355/356'sı tek kişiden. İkinci bir gözden geçiren/onaylayan gerekir veya sahip bunu açıkça yazmalı. |
| 11 | Ana sayfada ve sürüm sayfasında "Code signing policy" bölümü, izin verilen cümle ile | **Karşılanmıyor** | `README.md` içinde bu bölüm yok. Taslak bölüm 3'te. |
| 12 | Gizlilik politikası veya standart beyan | **Kısmen** | `docs/GIZLILIK.md` yazıldı; `README.md` ve `docs/KILAVUZ.md` §6 ona bağlı. Yayımlanmış bir adres yok ve sahibin gözden geçirmesi gerekiyor. Koşulun istediği kurulum sırasında gösterim ve kapatma seçeneği için karar sahibindedir: Güvenli Mod kapatılamaz (`docs/KILAVUZ.md` §11). |
| 13 | Güvenlik açığı arayan/sömüren araç yok | Karşılanıyor (plana göre) | `docs/PLAN.md` böyle bir özellik içermez. Faz 7 ekran yardımcısı açıkça onaylı tıklama ve yazmadır. |
| 14 | Kurulum ve kaldırma eşleşir; sistem değişiklikleri uyarılır | Bilinemez | MSI ve `.deb` tanımlı (`app/src-tauri/packaging/`); `test-msi.ps1` ve `test-deb.sh` CI'da kurulum, onarım, yükseltme ve kaldırmayı sınar. Bu güncellemede bu testlerin sonucu görülmedi. Kullanıcı belgesi: `docs/BT_KILAVUZU.md` §2, §8. |
| 15 | İkilide ürün adı ve sürüm metaverisi | Değerlendirilemez | `app/src-tauri/packaging/release.conf.json`: ürün adı "Evren Ajan (gayriresmi)"; `app/src-tauri/tauri.conf.json`: sürüm 0.1.0. Derlenmiş ikili bu güncellemede incelenmedi. |
| 16 | Her sürüm için manuel imza onayı | Bilinemez (süreç) | Sahibin işleyişine bağlı. Henüz tanımlı değil. |
| 17 | Gizlilik ve güvenlik sorunlarında SignPath ile işbirliği | Bilinemez (süreç) | Sahibin iletişim kanalı tanımlanmalı. |
| 18 | Çalıştırılabilir programlar için doğrulanabilir tanınırlık | **Karşılanmıyor** | Henüz sürüm ve kullanıcı yok. Sigstore kaynak belgesi bir kod imzası değildir ve bu koşulu karşılamaz. |

Ek bilgi (koşul değil): sertifika SignPath Foundation adına düzenlenir ve yayıncı olarak o görünür. SignPath başvuruyu kendi takdirinde kabul eder; itiraz ya da tahkim mekanizması yoktur (kaynak: about, apply sayfaları).

## 2. Başvuru metni (İngilizce) ve Türkçe anlamı

Alanlar `<...>` ile işaretli. Bunları yalnızca sahip doldurur.

> **Project name:** Evren AI Ajan (unofficial)
> **Repository:** `<repo URL, örn. https://github.com/EmreCogac/Evren-Ajan>`
> **License:** MIT (see `LICENSE`)
> **Project description:** An open-source desktop assistant for Turkish public servants that helps with office documents (Excel, Word, official letters). It is an unofficial, independent project. It is not an official product of any government institution, SSB, or the EVREN platform.
> **Download / release page:** `<URL of the first release page>`
> **Maintainer and contact:** `<full name>`, `<e-mail>`
> **Team roles:** Authors: `<names/GitHub logins>`; Reviewers: `<names>`; Approvers: `<names>`
> **Privacy statement:** `<URL to privacy policy>`
> **Code signing policy:** `<URL to the policy section>`
> **Build:** GitHub Actions workflow `.github/workflows/release.yml`

Türkçe anlamı:
- Proje adı: Evren AI Ajan (gayriresmi).
- Depo: `<depo adresi>`. Lisans: MIT.
- Açıklama: Memurlar için Excel, Word ve resmi yazı gibi ofis belgelerinde yardımcı olan açık kaynaklı bir masaüstü uygulaması. Bağımsız ve gayriresmi bir projedir; hiçbir kamu kurumunun, SSB'nin ya da EVREN platformunun resmi ürünü değildir.
- İlk sürüm sayfası: `<URL>`.
- İletişim: `<ad>`, `<e-posta>`.
- Roller: yazarlar, gözden geçirenler, onaylayanlar (bölüm 3'te tanımlı).
- Gizlilik politikası ve imza politikasının bağlantıları.
- Derleme: GitHub Actions, `release.yml` (T6.6).

## 3. Kod imzalama politikası — TASLAK

> **TASLAK — yalnızca SignPath başvurusu kabul edilip bu metin onaylandıktan sonra geçerlidir. Şimdi yayımlanmamalıdır.**
>
> ## Code signing policy
>
> [Yalnızca başvuru kabul edilirse yazılacak metin; bugün geçerli değil:] Free code signing provided by SignPath.io, certificate by SignPath Foundation
>
> This project is an unofficial, independent open-source project. It is not an official product of any government institution, SSB, or the EVREN platform.
>
> **Source and build.** Released binaries are built only from the repository `<repo URL>`, branch `main`, by the GitHub Actions workflow `release.yml`. Build scripts and CI configuration are part of the source and are reviewed like any other code.
>
> **Team roles.**
> - Authors (may commit without extra review): `<logins>`
> - Reviewers (every change not made by an author is reviewed by a team member): `<logins>`
> - Approvers (each signing request is approved by a team member): `<logins>`
>
> **Multi-factor authentication.** All team members use multi-factor authentication on GitHub and SignPath.
>
> **Approval.** Every release is manually approved for signing by an approver before signing.
>
> **Privacy.** The privacy statement is at `<privacy policy URL>`. It describes every network connection the program makes. (Owner: check this against the code before publishing; design rule in AGENTS.md §2.)
>
> **Contact and reports.** Report security or policy issues to `<e-mail>`.
>
> Türkçe özet: Bu bölüm, imzalı sürümleri kimin hazırladığını, kimin gözden geçirdiğini ve kimin onayladığını anlatır. Proje gayriresmidir.

## 4. Adımlar (sırayla)

1. **Sahip:** Ekip rollerini yaz (bölüm 3). İkinci bir gözden geçiren/onaylayan kişi belirle; tek kişiyse bunu açıkça yaz.
2. **Sahip:** GitHub hesaplarında ve SignPath'te MFA'yı aç (tüm ekip üyeleri için).
3. **Sahip:** Gizlilik politikası yaz. Güvenli Mod ile EVREN'e giden verileri anlat (`docs/PLAN.md` ve `README.md` ilkelerine uygun).
4. **Sahip + geliştirici:** İlk sürümü hazırla: `release.yml` (T6.6, `docs/SURUM.md`), indirme sayfası ve sürüm etiketi. Bu, koşul 5, 6 ve 8'i karşılar.
5. **Sahip:** İmza politikasını ana sayfaya ve sürüm sayfasına ekle (bölüm 3).
6. **Sahip:** `https://signpath.org/apply` sayfasından başvuruyu kendisi gönder. Kaynaklarda başvuru adımları görünmedi; sayfadaki adımları oku.
7. **Kabul edilirse:** SignPath projesini kur; ardından `release.yml` içine imza adımı eklenir (T6.10). Bu adımın SignPath belgesindeki ayrıntıları bu görevde açılıp doğrulanmadı.
8. **Maliyet:** Ana sayfa OSS projeler için ücretsiz olduğunu söyler. Sahibin kendi giderleri (alan adı, vb.) bu kaynaklarda yer almaz.
9. **Süre:** Kaynaklarda inceleme süresi yazmıyor. Süre bilinemez.

## 5. Red olursa alternatifler

Bu alternatifler yalnızca imzasız dağıtım içindir; satın alma önerilmez.
- Sigstore / cosign imzası ve SLSA provenance (`docs/PLAN.md` Faz 6, madde 2).
- Her sürümle birlikte SHA-256 özetleri ve doğrulama adımı (öneri).
- Kurulum kılavuzunda imzasız uygulamanın uyarılarını ve özet doğrulamasını anlatmak (öneri).
- Kurumsal dağıtım için `policy.toml` ile BT birimine kılavuz (T6.2).
- Resmi onay beklemeden, yalnızca kaynak koddan derleme yolunu belgelemek (`README.md`).

## Kaynaklar (erişim 2026-12-29)

- SignPath Foundation koşulları (OSS): https://signpath.org/terms.html — koşullar, MFA, roller, imza politikası, sorumluluk. Yalnızca "Code of conduct" bölümü taslak olarak işaretli.
- Ana sayfa: https://signpath.org/ — OSS için ücretsiz, sertifika SignPath Foundation adına.
- Hakkında: https://signpath.org/about.html — SignPath GmbH tarafından işletilir.
- Başvuru sayfası: https://signpath.org/apply — başvuru adımları bu metinde görünmedi.

Depo kanıtları: `LICENSE`, `NOTICE`, `Cargo.toml`, `deny.toml`, `.github/workflows/ci.yml`, `README.md`, `docs/PLAN.md`, `docs/TASKS.md` (T6.4, T6.10), `app/src/settings/privacy.ts`, `gh repo view`, `gh release list`, `gh api .../collaborators`, `git log`.

## Doğrulanamayanlar

- Başvuru adımları ve inceleme süresi (kaynakta yok).
- Ekip üyelerinin MFA durumu.
- Bağımlılıkların lisansları (`cargo deny check` çalıştırılmadı).
- Kötü amaçlı yazılım yokluğu (tarama yapılmadı).
- SignPath'in GitHub entegrasyon ayrıntıları (docs.signpath.io açılmadı).
