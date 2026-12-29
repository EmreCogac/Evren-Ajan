//! Safe, user-facing Turkish messages for EVREN errors.
//!
//! Messages are selected from the structured error variant only. They never
//! include server response text, status details, request identifiers, or
//! credentials.

use evren_policy::config::AdminPolicyError;

use crate::error::EvrenError;

/// Returns a short, plain Turkish message suitable for displaying to a user.
pub fn user_message(error: &EvrenError) -> &'static str {
    match error {
        EvrenError::RateLimited { .. } => {
            "İstek sınırına ulaşıldı. Lütfen biraz bekleyip tekrar deneyin."
        }
        EvrenError::ModelCapacityExhausted { .. } => {
            "EVREN şu anda yoğun. Lütfen kısa süre sonra tekrar deneyin."
        }
        EvrenError::ServiceBusy { .. } => {
            "EVREN şu anda meşgul. Lütfen kısa süre sonra tekrar deneyin."
        }
        EvrenError::ExecutionUnknown => {
            "İşlemin sonucu doğrulanamadı. Güvenliğiniz için otomatik olarak tekrar çalıştırılmadı."
        }
        EvrenError::TermsNotAccepted => {
            "Devam etmek için EVREN kullanım şartlarını okuyup onaylaman gerekiyor. Programdan çıkıp şunu çalıştır: evren-ajan login"
        }
        EvrenError::InsufficientCredits => {
            "EVREN krediniz yetersiz. Lütfen Kredi Merkezi'ni açıp hesabınızı kontrol edin."
        }
        EvrenError::Unexpected { .. } => {
            "EVREN beklenmeyen bir yanıt verdi. Lütfen daha sonra tekrar deneyin."
        }
        EvrenError::Connection => {
            "EVREN'e erişilemiyor. Anahtarını kontrol et veya bağlantıyı test et. Sorun sürerse BT birimine veya amirine bildir."
        }
        EvrenError::ProxyAuthRequired => {
            "Vekil sunucu (proxy) kullanıcı adı ve parola istiyor. Uygulamada bu ekrandaki düğmeyle, komut satırında \"evren-ajan proxy\" ile girebilirsin; bilgileri BT birimi verir."
        }
        EvrenError::Policy(problem) => match problem {
            AdminPolicyError::Unreadable => {
                "Yönetici ayarları okunamadı. Güvenli Mod kilitli. BT birimine bildir."
            }
            AdminPolicyError::Invalid => {
                "Yönetici ayarlarının biçimi geçersiz. Güvenli Mod kilitli. BT birimine bildir."
            }
            AdminPolicyError::Untrusted => {
                "Yönetici ayarlarının güvenilir bir yönetici tarafından konulduğu doğrulanamadı. Güvenli Mod kilitli. BT birimine bildir."
            }
        },
        EvrenError::InvalidModelId => "Geçersiz model kimliği. Lütfen listeden bir model seçin.",
    }
}

impl EvrenError {
    /// Returns the safe Turkish message for this error.
    pub fn user_message(&self) -> &'static str {
        user_message(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_error_variant_has_a_message() {
        let errors = [
            EvrenError::RateLimited { retry_after: None },
            EvrenError::ModelCapacityExhausted { retry_after: None },
            EvrenError::ServiceBusy { retry_after: None },
            EvrenError::ExecutionUnknown,
            EvrenError::TermsNotAccepted,
            EvrenError::InsufficientCredits,
            EvrenError::Unexpected { status: 500 },
            EvrenError::Connection,
            EvrenError::ProxyAuthRequired,
            EvrenError::InvalidModelId,
        ];

        for error in errors {
            assert!(!user_message(&error).is_empty());
            assert_eq!(error.user_message(), user_message(&error));
        }
    }

    #[test]
    fn connection_message_matches_the_api_guidance() {
        assert_eq!(
            EvrenError::Connection.user_message(),
            "EVREN'e erişilemiyor. Anahtarını kontrol et veya bağlantıyı test et. Sorun sürerse BT birimine veya amirine bildir."
        );
    }

    #[test]
    fn sensitive_input_is_not_in_messages() {
        let error = EvrenError::classify(400, Some("evren_llm_secret"), None);
        let message = error.user_message();
        assert!(!message.contains("evren_llm_secret"));
        assert!(!message.contains("400"));
    }

    #[test]
    fn execution_unknown_does_not_suggest_an_automatic_retry() {
        let message = EvrenError::ExecutionUnknown.user_message();
        assert!(message.contains("otomatik olarak tekrar çalıştırılmadı"));
        assert!(!message.contains("tekrar deneyin"));
    }

    #[test]
    fn insufficient_credits_points_to_credit_center() {
        assert!(
            EvrenError::InsufficientCredits
                .user_message()
                .contains("Kredi Merkezi")
        );
    }
}
