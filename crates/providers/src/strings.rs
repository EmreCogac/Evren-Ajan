//! Every literal here must be absent from a public build. CI reads this file
//! and searches the release programs for each of them, so keep one literal per
//! constant, without escapes, and list it in `BUILD_STRINGS`.

pub const MARKER: &str = "evren-providers:open-build";
pub const MODE_CLOSED: &str = "Açık Mod kapalı olduğu için başka bir sağlayıcı kullanılamaz.";
pub const EVREN_ONLY: &str =
    "Bu modelle resimden yazı okuma, ekran yardımcısı ve günlük kota bilgisi kullanılamaz.";
pub const BAD_ADDRESS: &str = "Sağlayıcı adresi kabul edilmedi. https ile başlayan bir adres yaz.";
pub const BAD_KEY: &str = "Sağlayıcı anahtarı kabul edilmedi. Anahtarı kontrol edip yeniden gir.";
pub const BLOCKED: &str = "Güvenlik kuralı sağlayıcıya giden bu isteği durdurdu.";
pub const UNREACHABLE: &str = "Sağlayıcıya erişilemiyor. İnternet bağlantını ve adresi kontrol et.";
pub const PROXY_LOGIN: &str = "Sağlayıcıya giderken vekil sunucu kullanıcı adı ve parola istedi.";
pub const SETUP: &str = "Sağlayıcıya güvenli bağlantı hazırlanamadı. BT birimine bildir.";
pub const BAD_ANSWER: &str = "Sağlayıcının yanıtı okunamadı. Lütfen tekrar dene.";
pub const REFUSED: &str = "Sağlayıcı isteği kabul etmedi. Anahtarını ve model adını kontrol et.";
pub const MODEL_NOT_FOUND: &str =
    "Sağlayıcıda bu model bulunamadı. Model adını ve adresi kontrol et.";
pub const NO_CREDIT: &str = "Sağlayıcı hesabında kredi kalmamış. Hesabını kontrol et.";
pub const TOO_MANY_REQUESTS: &str =
    "Sağlayıcıya çok fazla istek gitti. Biraz bekleyip tekrar dene.";
pub const TOO_LONG: &str = "Konuşma bu model için fazla uzun. Yeni bir konuşma başlat.";
pub const SERVER_TROUBLE: &str = "Sağlayıcının sunucusunda sorun var. Biraz sonra tekrar dene.";
pub const INTERRUPTED: &str = "Sağlayıcının yanıtı yarıda kesildi. Lütfen tekrar dene.";
pub const NOT_SAVED_HERE: &str =
    "Sağlayıcıyla yapılan konuşma saklanmaz ve eski sohbetler ona açılmaz.";
pub const NO_MEMORY_HERE: &str = "Hafıza notların sağlayıcıya gönderilmez.";
pub const KEY_NEEDED: &str = "Bu adres için sağlayıcı anahtarını yeniden girmen gerekiyor.";
pub const HOST_UNCONFIRMED: &str = "Adres, onayladığın sunucu adıyla aynı değil. Yeniden onayla.";
pub const BAD_MODEL: &str = "Model adını boşluk ve tırnak olmadan yaz.";
pub const NEEDS_OPEN: &str = "Sağlayıcı yalnızca Açık Mod'dayken eklenebilir ve denenebilir.";
pub const SIDE_CHANGED: &str =
    "Mod veya sağlayıcı değiştiği için konuşma bitti. Mesajını yeniden gönderebilirsin.";
pub const ANSWERED_BY: &str = "Yeni bir konuşma başladı. Bunu eklediğin sağlayıcı yanıtlıyor:";
pub const ANSWERED_BY_EVREN: &str = "Eklenmiş bir sağlayıcı yok; bu konuşmayı EVREN yanıtlıyor.";
