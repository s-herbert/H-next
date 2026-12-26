//! Explicit catalog lookups for local servers and OpenRouter.
use super::*;
use iced_widget::column;

impl Panel {
    pub(super) fn catalog_panel(&self) -> View<'_> {
        use Control::*;
        const PAGE: usize = 6;
        let selected = &self.fields[Field::Model as usize];
        let router = self.protocol() == "openrouter";
        let mut body = column![].spacing(9);
        let loading = self.looking_up();
        let empty = self.directory.models.is_empty();
        let action = if loading {
            "Cancel"
        } else if !empty {
            "Refresh"
        } else if router {
            "Browse OpenRouter models"
        } else {
            "Find installed models"
        };
        let fetch = button(text(action).size(14)).on_press(Change(LoadCatalog));
        if empty || loading {
            let message = if loading {
                "Looking for models…"
            } else if !self.directory.note.is_empty() {
                &self.directory.note
            } else if router {
                "Browse the public list without sharing a key or messages."
            } else {
                "Make sure the local server is running. No key or messages are sent."
            };
            return body.push(fetch).push(hint(message)).into();
        }
        if !self.browsing {
            let selected = self.listed(selected).ok();
            return body
                .push(
                    row![
                        button(text("Browse models").size(14)).on_press(Change(Browse)),
                        fetch.style(look::ghost)
                    ]
                    .spacing(8),
                )
                .push(selected.filter(|m| m.prices.is_some()).map(|m| {
                    column![
                        text(m.describe()).size(13).color(MUTED),
                        button(text("Use listed rates").size(13))
                            .style(look::ghost)
                            .on_press(Change(CopyRates(m.id.clone())))
                    ]
                    .spacing(4)
                }))
                .into();
        }
        let query = self.query.trim().to_lowercase();
        let matching = self.directory.models.iter().filter(|m| m.matches(&query));
        let count = matching.clone().count();
        let pages = count.div_ceil(PAGE).max(1);
        let page = self.catalog_page.min(pages - 1);
        body = body.push(
            row![
                text_input("Find a model", &self.query)
                    .on_input(|s| Change(Filter(s)))
                    .width(Fill),
                fetch.style(look::ghost),
                button(glyph(Icon::Close, 17., MUTED))
                    .style(look::ghost)
                    .on_press(Change(Browse)),
            ]
            .align_y(Center)
            .spacing(6),
        );
        body = body.push(hint(if count == 0 {
            "No matching models"
        } else {
            &self.directory.note
        }));
        if pages > 1 {
            body = body.push(
                row![
                    button(text("Previous").size(13))
                        .style(look::ghost)
                        .on_press_maybe(page.checked_sub(1).map(|p| Change(CatalogPage(p)))),
                    text(format!("{} of {pages}", page + 1))
                        .size(13)
                        .color(MUTED)
                        .width(Fill)
                        .center(),
                    button(text("Next").size(13))
                        .style(look::ghost)
                        .on_press_maybe(
                            (page + 1 < pages).then_some(Change(CatalogPage(page + 1)))
                        )
                ]
                .align_y(Center),
            );
        }
        for model in matching.skip(page * PAGE).take(PAGE) {
            let picked = &model.id == selected;
            let name = if model.name.is_empty() {
                &model.id
            } else {
                &model.name
            };
            let mut info = column![
                text(name)
                    .size(15)
                    .font(STRONG)
                    .wrapping(Wrapping::WordOrGlyph),
                (name != &model.id).then(|| hint(&model.id).wrapping(Wrapping::WordOrGlyph))
            ]
            .spacing(3)
            .width(Fill);
            if router {
                info = info.push(text(model.describe()).size(12).color(MUTED));
            }
            body = body.push(
                button(
                    row![
                        info,
                        glyph(
                            if picked { Icon::Check } else { Icon::Right },
                            16.,
                            if picked { ACCENT } else { MUTED }
                        )
                    ]
                    .spacing(6)
                    .align_y(Center),
                )
                .width(Fill)
                .style(look::ghost)
                .on_press(Change(Pick(model.id.clone()))),
            );
        }
        body.into()
    }
}
