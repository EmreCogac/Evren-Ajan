pub fn escape_think_tags(input: &str) -> String {
    input
        .replace("<think>", "&lt;think&gt;")
        .replace("</think>", "<\\/think>")
}

#[cfg(test)]
mod tests {
    use super::escape_think_tags;

    #[test]
    fn escapes_both_tags_and_preserves_other_text() {
        assert_eq!(
            escape_think_tags("Türkçe <think>gizli</think> 🙂"),
            "Türkçe &lt;think&gt;gizli<\\/think> 🙂"
        );
    }

    #[test]
    fn preserves_unescaped_text_and_existing_escape_sequences() {
        let input = "ünicode 🙂 &lt;think&gt; <other>";
        assert_eq!(escape_think_tags(input), input);
    }
}
