use cue::palette::Palette;

#[test]
fn edit_in_the_middle_of_multibyte_text() {
    let mut palette = Palette::sample();
    palette.insert("é界");
    palette.move_left();
    assert_eq!(&palette.query()[..palette.caret()], "é");
    palette.insert("🙂");
    palette.move_end();
    palette.backspace();
    assert_eq!(palette.query(), "é🙂");
    palette.move_home();
    palette.move_right();
    palette.delete();
    assert_eq!(palette.query(), "é");
    assert_eq!(palette.caret(), "é".len());
    palette.delete();
    palette.move_home();
    palette.backspace();
    assert_eq!(palette.query(), "é");
}

#[test]
fn keeps_the_query_on_one_line() {
    let mut palette = Palette::sample();
    palette.insert("ab\n\r\0\tcd");
    assert_eq!(palette.query(), "abcd");
}

#[test]
fn filtering_keeps_a_matching_selection() {
    let mut palette = Palette::sample();
    palette.set_capacity(3);
    palette.move_selection(11);
    palette.insert("PLE 1");
    assert_eq!(palette.selected_title(), Some("Sample 12"));
    palette.insert("7");
    assert_eq!(palette.selected_title(), Some("Sample 17"));
    palette.insert("8");
    assert_eq!(palette.visible_rows().count(), 0);
    assert_eq!(palette.selected_title(), None);
    assert!(!palette.select_visible(0));
    palette.backspace();
    assert_eq!(palette.selected_title(), Some("Sample 17"));
}

#[test]
fn arrows_keep_the_selection_in_view_when_the_palette_resizes() {
    let mut palette = Palette::sample();
    palette.set_capacity(3);
    palette.move_selection(3);
    assert_eq!(
        palette.visible_rows().collect::<Vec<_>>(),
        [
            ("Sample 02", false),
            ("Sample 03", false),
            ("Sample 04", true)
        ]
    );
    palette.set_capacity(1);
    assert_eq!(
        palette.visible_rows().collect::<Vec<_>>(),
        [("Sample 04", true)]
    );
    palette.set_capacity(0);
    assert_eq!(palette.visible_rows().count(), 0);
    assert!(!palette.select_visible(0));
    palette.set_capacity(2);
    assert_eq!(palette.selected_title(), Some("Sample 04"));
    palette.move_selection(isize::MIN);
    assert_eq!(palette.selected_title(), Some("Sample 01"));
}

#[test]
fn scroll_and_pointer_hit_testing_use_visible_offsets() {
    let mut palette = Palette::sample();
    palette.set_capacity(4);
    palette.scroll(5);
    assert_eq!(palette.selected_title(), Some("Sample 06"));
    assert!(palette.select_visible(2));
    assert_eq!(palette.selected_title(), Some("Sample 08"));
    palette.scroll(1);
    assert_eq!(palette.selected_title(), Some("Sample 08"));
    assert!(!palette.select_visible(4));
    palette.scroll(isize::MAX);
    assert_eq!(palette.visible_rows().last(), Some(("Sample 24", false)));
    palette.move_selection(isize::MAX);
    assert_eq!(palette.selected_title(), Some("Sample 24"));
    palette.set_capacity(30);
    assert!(!palette.select_visible(24));
    assert_eq!(palette.visible_rows().count(), 24);
}
