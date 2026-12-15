use super::{Deck, Slide};

const MAX_SELECTOR_BYTES: usize = 8192;

impl Deck {
    pub(super) fn selected_slides(
        &self,
        selection: Option<&str>,
        include_hidden: bool,
    ) -> Result<Vec<&Slide>, String> {
        let mut selected = Vec::new();
        let mut seen = vec![false; self.slides.len()];
        if let Some(selection) = selection {
            if selection.len() > MAX_SELECTOR_BYTES {
                return Err(format!(
                    "slide selection exceeds {MAX_SELECTOR_BYTES} bytes"
                ));
            }
            for item in selection.split(',') {
                let (first, last) = match item.split_once('-') {
                    Some((first, last)) => {
                        let first = self.slide_number(first)?;
                        let last = self.slide_number(last)?;
                        (first.min(last), first.max(last))
                    }
                    None => {
                        let index = self.slide_number(item)?;
                        (index, index)
                    }
                };
                for (slide, seen) in self.slides[first..=last]
                    .iter()
                    .zip(&mut seen[first..=last])
                {
                    if !std::mem::replace(seen, true) {
                        selected.push(slide);
                    }
                }
            }
        } else {
            selected.extend(&self.slides);
        }
        if !include_hidden {
            selected.retain(|slide| !slide.hidden);
        }
        if selected.is_empty() {
            return Err("slide selection is empty after filtering".into());
        }
        Ok(selected)
    }

    fn slide_number(&self, input: &str) -> Result<usize, String> {
        let token = input.trim();
        if token.is_empty() || !token.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(format!("invalid slide number {token:?}"));
        }
        token
            .parse::<usize>()
            .ok()
            .filter(|index| (1..=self.slides.len()).contains(index))
            .map(|index| index - 1)
            .ok_or_else(|| format!("slide number {token:?} is outside the deck"))
    }
}
