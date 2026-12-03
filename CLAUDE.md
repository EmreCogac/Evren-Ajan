# CLAUDE.md

Bu projenin tüm talimatları AGENTS.md dosyasındadır. Her oturumun başında onu oku ve kurallarına eksiksiz uy.

@AGENTS.md

## Her oturumun başında

1. `git pull --rebase origin main` çalıştır.
2. `docs/TASKS.md` dosyasını oku ve AGENTS.md'deki "Görev akışı" bölümüne göre çalış.
3. Kendi ajan adını kullan: `AGENT_NAME` ortam değişkeni tanımlıysa onu, değilse `claude-code/<model>` biçimini (örn. `claude-code/opus-5.5`; çalışan gerçek modeli yaz).

## Claude Code'a özel notlar

- AGENTS.md ile bu dosya çelişirse AGENTS.md geçerlidir.
- `reference/` klasörüne yazma, düzenleme veya silme işlemi yapma; yalnızca oku. Klasör eksikse AGENTS.md §3'teki indirme adımını uygula.
- Yalnızca AGENTS.md'deki "⏳ Aktif" olarak işaretli faz üzerinde çalış.
- Güvenlikle veya kapsamla ilgili belirsiz bir karar varsa koda geçmeden önce sor.
- Bir görevi bitirmeden önce `cargo fmt`, `cargo clippy -- -D warnings` ve `cargo test` çalıştır.
