use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use libadwaita as adw;

use crate::config::{ColorSchemePreference, Config, CursorStyle, Profile};
use crate::renderer::atlas::GlyphAtlas;
use crate::themes::Theme;

pub fn show_preferences(
    parent: &adw::ApplicationWindow,
    config: Rc<RefCell<Config>>,
    on_apply: Rc<dyn Fn()>,
) {
    let dialog = adw::PreferencesDialog::builder()
        .title("LTerm Preferences")
        .search_enabled(true)
        .build();

    // =========================================================================
    // Page 1: Appearance & Themes
    // =========================================================================
    let appearance_page = adw::PreferencesPage::builder()
        .title("Appearance")
        .icon_name("preferences-desktop-theme-symbolic")
        .build();

    let theme_group = adw::PreferencesGroup::builder()
        .title("Color Theme")
        .description("Built-in and custom themes (~/.config/lterm/themes/*.toml)")
        .build();

    let themes = Theme::all_themes();
    let theme_names: Vec<&str> = themes.iter().map(|t| t.name.as_str()).collect();
    let theme_list = gtk4::StringList::new(&theme_names);
    let current_theme_idx = themes
        .iter()
        .position(|t| t.id == config.borrow().theme_id)
        .unwrap_or(0) as u32;

    let theme_row = adw::ComboRow::builder()
        .title("Theme")
        .subtitle("Instant GPU palette switch")
        .model(&theme_list)
        .selected(current_theme_idx)
        .build();

    // Palette swatch preview row
    let swatch_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 4);
    swatch_box.set_valign(gtk4::Align::Center);
    let swatch_row = adw::ActionRow::builder()
        .title("Palette Preview")
        .subtitle("Active theme colors")
        .build();
    swatch_row.add_suffix(&swatch_box);

    let update_swatches = {
        let swatch_box = swatch_box.clone();
        let cfg = config.clone();
        Rc::new(move || {
            while let Some(child) = swatch_box.first_child() {
                swatch_box.remove(&child);
            }
            let t = cfg.borrow().active_theme();
            let mut colors = vec![t.background, t.foreground, t.accent];
            colors.extend_from_slice(&t.palette[1..7]);
            for c in colors {
                let dot = gtk4::DrawingArea::builder()
                    .content_width(16)
                    .content_height(16)
                    .build();
                dot.set_draw_func(move |_, cr, w, h| {
                    cr.set_source_rgb(
                        c.r as f64 / 255.0,
                        c.g as f64 / 255.0,
                        c.b as f64 / 255.0,
                    );
                    cr.arc(w as f64 / 2.0, h as f64 / 2.0, (w.min(h) as f64 / 2.0) - 1.0, 0.0, std::f64::consts::TAU);
                    let _ = cr.fill();
                });
                swatch_box.append(&dot);
            }
        })
    };
    update_swatches();

    {
        let cfg = config.clone();
        let apply = on_apply.clone();
        let themes_clone = themes.clone();
        let update_swatches = update_swatches.clone();
        theme_row.connect_selected_notify(move |row| {
            let idx = row.selected() as usize;
            if let Some(t) = themes_clone.get(idx) {
                cfg.borrow_mut().theme_id = t.id.clone();
                let _ = cfg.borrow().save();
                update_swatches();
                apply();
            }
        });
    }
    theme_group.add(&theme_row);
    theme_group.add(&swatch_row);

    let import_btn = gtk4::Button::builder()
        .label("Import…")
        .valign(gtk4::Align::Center)
        .build();
    let import_row = adw::ActionRow::builder()
        .title("Import Kitty / Alacritty Theme")
        .subtitle("Convert .conf or .toml theme into ~/.config/lterm/themes/")
        .build();
    import_row.add_suffix(&import_btn);
    {
        let dlg_parent = dialog.clone();
        let cfg = config.clone();
        let apply = on_apply.clone();
        import_btn.connect_clicked(move |_| {
            show_theme_importer(&dlg_parent, cfg.clone(), apply.clone());
        });
    }
    theme_group.add(&import_row);

    let scheme_list = gtk4::StringList::new(&["Follow System", "Force Dark", "Force Light"]);
    let scheme_idx = match config.borrow().color_scheme {
        ColorSchemePreference::System => 0,
        ColorSchemePreference::Dark => 1,
        ColorSchemePreference::Light => 2,
    };
    let scheme_row = adw::ComboRow::builder()
        .title("Libadwaita Color Scheme")
        .model(&scheme_list)
        .selected(scheme_idx)
        .build();
    {
        let cfg = config.clone();
        let apply = on_apply.clone();
        scheme_row.connect_selected_notify(move |row| {
            let pref = match row.selected() {
                0 => ColorSchemePreference::System,
                1 => ColorSchemePreference::Dark,
                _ => ColorSchemePreference::Light,
            };
            cfg.borrow_mut().color_scheme = pref;
            let _ = cfg.borrow().save();
            apply();
        });
    }
    theme_group.add(&scheme_row);

    let tint_row = adw::SwitchRow::builder()
        .title("Tint Window Chrome with Theme")
        .subtitle("Blend headerbar and tab bar with terminal background")
        .active(config.borrow().tint_window_with_theme)
        .build();
    {
        let cfg = config.clone();
        let apply = on_apply.clone();
        tint_row.connect_active_notify(move |row| {
            cfg.borrow_mut().tint_window_with_theme = row.is_active();
            let _ = cfg.borrow().save();
            apply();
        });
    }
    theme_group.add(&tint_row);
    appearance_page.add(&theme_group);

    let window_group = adw::PreferencesGroup::builder()
        .title("Window & Surface")
        .build();

    let opacity_adj = gtk4::Adjustment::new(
        config.borrow().background_opacity as f64,
        0.20,
        1.00,
        0.02,
        0.10,
        0.0,
    );
    let opacity_row = adw::SpinRow::builder()
        .title("Background Opacity")
        .subtitle("Requires Wayland/X11 compositor")
        .adjustment(&opacity_adj)
        .digits(2)
        .build();
    {
        let cfg = config.clone();
        let apply = on_apply.clone();
        opacity_row.connect_value_notify(move |row| {
            cfg.borrow_mut().background_opacity = row.value() as f32;
            let _ = cfg.borrow().save();
            apply();
        });
    }
    window_group.add(&opacity_row);

    let pad_x_adj = gtk4::Adjustment::new(config.borrow().padding_x as f64, 0.0, 48.0, 1.0, 4.0, 0.0);
    let pad_x_row = adw::SpinRow::builder()
        .title("Horizontal Padding (px)")
        .adjustment(&pad_x_adj)
        .digits(0)
        .build();
    {
        let cfg = config.clone();
        let apply = on_apply.clone();
        pad_x_row.connect_value_notify(move |row| {
            cfg.borrow_mut().padding_x = row.value() as f32;
            let _ = cfg.borrow().save();
            apply();
        });
    }
    window_group.add(&pad_x_row);

    let pad_y_adj = gtk4::Adjustment::new(config.borrow().padding_y as f64, 0.0, 48.0, 1.0, 4.0, 0.0);
    let pad_y_row = adw::SpinRow::builder()
        .title("Vertical Padding (px)")
        .adjustment(&pad_y_adj)
        .digits(0)
        .build();
    {
        let cfg = config.clone();
        let apply = on_apply.clone();
        pad_y_row.connect_value_notify(move |row| {
            cfg.borrow_mut().padding_y = row.value() as f32;
            let _ = cfg.borrow().save();
            apply();
        });
    }
    window_group.add(&pad_y_row);

    let tab_single_row = adw::SwitchRow::builder()
        .title("Always Show Tab Bar")
        .subtitle("Keep tab bar visible even when only one tab is open")
        .active(config.borrow().show_tab_bar_single)
        .build();
    {
        let cfg = config.clone();
        let apply = on_apply.clone();
        tab_single_row.connect_active_notify(move |row| {
            cfg.borrow_mut().show_tab_bar_single = row.is_active();
            let _ = cfg.borrow().save();
            apply();
        });
    }
    window_group.add(&tab_single_row);

    let crt_row = adw::SwitchRow::builder()
        .title("CRT Scanlines Shader")
        .subtitle("Subtle GPU scanline pass on terminal output")
        .active(config.borrow().crt_effect)
        .build();
    {
        let cfg = config.clone();
        let apply = on_apply.clone();
        crt_row.connect_active_notify(move |row| {
            cfg.borrow_mut().crt_effect = row.is_active();
            let _ = cfg.borrow().save();
            apply();
        });
    }
    window_group.add(&crt_row);

    let bg_shader_row = adw::SwitchRow::builder()
        .title("Crystal Background Shader")
        .subtitle("Subtle GPU grid & gradient rendered behind terminal")
        .active(config.borrow().bg_shader)
        .build();
    {
        let cfg = config.clone();
        let apply = on_apply.clone();
        bg_shader_row.connect_active_notify(move |row| {
            cfg.borrow_mut().bg_shader = row.is_active();
            let _ = cfg.borrow().save();
            apply();
        });
    }
    window_group.add(&bg_shader_row);

    let bg_img_row = adw::EntryRow::builder()
        .title("Background Wallpaper Path (empty = none)")
        .text(&config.borrow().bg_image_path)
        .build();
    {
        let cfg = config.clone();
        let apply = on_apply.clone();
        bg_img_row.connect_changed(move |row| {
            cfg.borrow_mut().bg_image_path = row.text().to_string();
            let _ = cfg.borrow().save();
            apply();
        });
    }
    window_group.add(&bg_img_row);

    let bg_img_op_adj = gtk4::Adjustment::new(
        config.borrow().bg_image_opacity as f64,
        0.05,
        1.00,
        0.05,
        0.10,
        0.0,
    );
    let bg_img_op_row = adw::SpinRow::builder()
        .title("Wallpaper Opacity")
        .adjustment(&bg_img_op_adj)
        .digits(2)
        .build();
    {
        let cfg = config.clone();
        let apply = on_apply.clone();
        bg_img_op_row.connect_value_notify(move |row| {
            cfg.borrow_mut().bg_image_opacity = row.value() as f32;
            let _ = cfg.borrow().save();
            apply();
        });
    }
    window_group.add(&bg_img_op_row);

    appearance_page.add(&window_group);
    dialog.add(&appearance_page);

    // =========================================================================
    // Page 2: Text & Font
    // =========================================================================
    let text_page = adw::PreferencesPage::builder()
        .title("Text & Font")
        .icon_name("font-x-generic-symbolic")
        .build();

    let font_group = adw::PreferencesGroup::builder()
        .title("Typography & GPU Glyph Atlas")
        .description("Customize font face, sizing, and cell spacing")
        .build();

    let mut fonts = GlyphAtlas::list_monospace_fonts();
    let current_font = config.borrow().font_family.clone();
    if !fonts.iter().any(|f| f == &current_font) {
        fonts.insert(0, current_font.clone());
    }
    let font_refs: Vec<&str> = fonts.iter().map(|s| s.as_str()).collect();
    let font_list = gtk4::StringList::new(&font_refs);
    let font_idx = fonts.iter().position(|f| f == &current_font).unwrap_or(0) as u32;

    let font_row = adw::ComboRow::builder()
        .title("Font Family")
        .model(&font_list)
        .selected(font_idx)
        .build();
    {
        let cfg = config.clone();
        let apply = on_apply.clone();
        let fonts_clone = fonts.clone();
        font_row.connect_selected_notify(move |row| {
            if let Some(f) = fonts_clone.get(row.selected() as usize) {
                cfg.borrow_mut().font_family = f.clone();
                let _ = cfg.borrow().save();
                apply();
            }
        });
    }
    font_group.add(&font_row);

    let size_adj = gtk4::Adjustment::new(config.borrow().font_size as f64, 6.0, 48.0, 0.5, 2.0, 0.0);
    let size_row = adw::SpinRow::builder()
        .title("Font Size (pt)")
        .adjustment(&size_adj)
        .digits(1)
        .build();
    {
        let cfg = config.clone();
        let apply = on_apply.clone();
        size_row.connect_value_notify(move |row| {
            cfg.borrow_mut().font_size = row.value() as f32;
            let _ = cfg.borrow().save();
            apply();
        });
    }
    font_group.add(&size_row);

    let lh_adj = gtk4::Adjustment::new(config.borrow().line_height as f64, 0.80, 2.20, 0.05, 0.10, 0.0);
    let lh_row = adw::SpinRow::builder()
        .title("Line Height Multiplier")
        .adjustment(&lh_adj)
        .digits(2)
        .build();
    {
        let cfg = config.clone();
        let apply = on_apply.clone();
        lh_row.connect_value_notify(move |row| {
            cfg.borrow_mut().line_height = row.value() as f32;
            let _ = cfg.borrow().save();
            apply();
        });
    }
    font_group.add(&lh_row);

    let ls_adj = gtk4::Adjustment::new(config.borrow().letter_spacing as f64, -4.0, 12.0, 0.5, 1.0, 0.0);
    let ls_row = adw::SpinRow::builder()
        .title("Letter Spacing (px)")
        .adjustment(&ls_adj)
        .digits(1)
        .build();
    {
        let cfg = config.clone();
        let apply = on_apply.clone();
        ls_row.connect_value_notify(move |row| {
            cfg.borrow_mut().letter_spacing = row.value() as f32;
            let _ = cfg.borrow().save();
            apply();
        });
    }
    font_group.add(&ls_row);

    let bold_bright_row = adw::SwitchRow::builder()
        .title("Draw Bold Text in Bright Colors")
        .active(config.borrow().bold_is_bright)
        .build();
    {
        let cfg = config.clone();
        let apply = on_apply.clone();
        bold_bright_row.connect_active_notify(move |row| {
            cfg.borrow_mut().bold_is_bright = row.is_active();
            let _ = cfg.borrow().save();
            apply();
        });
    }
    font_group.add(&bold_bright_row);

    let lig_row = adw::SwitchRow::builder()
        .title("Font Ligatures")
        .subtitle("Shape operator sequences (->, =>, !=, ===) via GPU")
        .active(config.borrow().enable_ligatures)
        .build();
    {
        let cfg = config.clone();
        let apply = on_apply.clone();
        lig_row.connect_active_notify(move |row| {
            cfg.borrow_mut().enable_ligatures = row.is_active();
            let _ = cfg.borrow().save();
            apply();
        });
    }
    font_group.add(&lig_row);

    let gamma_adj = gtk4::Adjustment::new(config.borrow().text_gamma as f64, 0.50, 2.20, 0.05, 0.20, 0.0);
    let gamma_row = adw::SpinRow::builder()
        .title("Text Gamma / Contrast")
        .subtitle("Adjust glyph alpha curve in fragment shader")
        .adjustment(&gamma_adj)
        .digits(2)
        .build();
    {
        let cfg = config.clone();
        let apply = on_apply.clone();
        gamma_row.connect_value_notify(move |row| {
            cfg.borrow_mut().text_gamma = row.value() as f32;
            let _ = cfg.borrow().save();
            apply();
        });
    }
    font_group.add(&gamma_row);
    text_page.add(&font_group);
    dialog.add(&text_page);

    // =========================================================================
    // Page 3: Tweaks & Behavior
    // =========================================================================
    let tweaks_page = adw::PreferencesPage::builder()
        .title("Tweaks")
        .icon_name("preferences-system-symbolic")
        .build();

    let cursor_group = adw::PreferencesGroup::builder()
        .title("Cursor")
        .build();

    let cursor_list = gtk4::StringList::new(&["Block", "Underline", "Beam"]);
    let cursor_idx = match config.borrow().cursor_style {
        CursorStyle::Block => 0,
        CursorStyle::Underline => 1,
        CursorStyle::Beam => 2,
    };
    let cursor_row = adw::ComboRow::builder()
        .title("Cursor Shape")
        .model(&cursor_list)
        .selected(cursor_idx)
        .build();
    {
        let cfg = config.clone();
        let apply = on_apply.clone();
        cursor_row.connect_selected_notify(move |row| {
            let style = match row.selected() {
                0 => CursorStyle::Block,
                1 => CursorStyle::Underline,
                _ => CursorStyle::Beam,
            };
            cfg.borrow_mut().cursor_style = style;
            let _ = cfg.borrow().save();
            apply();
        });
    }
    cursor_group.add(&cursor_row);

    let blink_row = adw::SwitchRow::builder()
        .title("Blinking Cursor")
        .active(config.borrow().cursor_blink)
        .build();
    {
        let cfg = config.clone();
        let apply = on_apply.clone();
        blink_row.connect_active_notify(move |row| {
            cfg.borrow_mut().cursor_blink = row.is_active();
            let _ = cfg.borrow().save();
            apply();
        });
    }
    cursor_group.add(&blink_row);
    tweaks_page.add(&cursor_group);

    let behavior_group = adw::PreferencesGroup::builder()
        .title("Scrolling & Interaction")
        .build();

    let sb_adj = gtk4::Adjustment::new(config.borrow().scrollback_lines as f64, 500.0, 200_000.0, 1000.0, 5000.0, 0.0);
    let sb_row = adw::SpinRow::builder()
        .title("Scrollback Buffer (lines)")
        .adjustment(&sb_adj)
        .digits(0)
        .build();
    {
        let cfg = config.clone();
        let apply = on_apply.clone();
        sb_row.connect_value_notify(move |row| {
            cfg.borrow_mut().scrollback_lines = row.value() as usize;
            let _ = cfg.borrow().save();
            apply();
        });
    }
    behavior_group.add(&sb_row);

    let sm_adj = gtk4::Adjustment::new(config.borrow().scroll_multiplier, 0.5, 12.0, 0.5, 1.0, 0.0);
    let sm_row = adw::SpinRow::builder()
        .title("Scroll Speed Multiplier")
        .adjustment(&sm_adj)
        .digits(1)
        .build();
    {
        let cfg = config.clone();
        let apply = on_apply.clone();
        sm_row.connect_value_notify(move |row| {
            cfg.borrow_mut().scroll_multiplier = row.value();
            let _ = cfg.borrow().save();
            apply();
        });
    }
    behavior_group.add(&sm_row);

    let smooth_row = adw::SwitchRow::builder()
        .title("Smooth Pixel Scrolling")
        .subtitle("Sub-cell smooth scrollback on mouse wheel and touchpad")
        .active(config.borrow().smooth_scroll)
        .build();
    {
        let cfg = config.clone();
        smooth_row.connect_active_notify(move |row| {
            cfg.borrow_mut().smooth_scroll = row.is_active();
            let _ = cfg.borrow().save();
        });
    }
    behavior_group.add(&smooth_row);

    let copy_sel_row = adw::SwitchRow::builder()
        .title("Copy on Select")
        .subtitle("Automatically copy selected text to clipboard")
        .active(config.borrow().copy_on_select)
        .build();
    {
        let cfg = config.clone();
        copy_sel_row.connect_active_notify(move |row| {
            cfg.borrow_mut().copy_on_select = row.is_active();
            let _ = cfg.borrow().save();
        });
    }
    behavior_group.add(&copy_sel_row);

    let vbell_row = adw::SwitchRow::builder()
        .title("Visual Bell Flash")
        .subtitle("Subtle GPU accent flash on terminal bell")
        .active(config.borrow().visual_bell)
        .build();
    {
        let cfg = config.clone();
        vbell_row.connect_active_notify(move |row| {
            cfg.borrow_mut().visual_bell = row.is_active();
            let _ = cfg.borrow().save();
        });
    }
    behavior_group.add(&vbell_row);

    let notif_row = adw::SwitchRow::builder()
        .title("Notify When Command Finishes")
        .subtitle("Send desktop notification when background tab finishes")
        .active(config.borrow().notify_command_done)
        .build();
    {
        let cfg = config.clone();
        notif_row.connect_active_notify(move |row| {
            cfg.borrow_mut().notify_command_done = row.is_active();
            let _ = cfg.borrow().save();
        });
    }
    behavior_group.add(&notif_row);

    let restore_row = adw::SwitchRow::builder()
        .title("Restore Previous Session")
        .subtitle("Reopen previous tabs and directories on startup")
        .active(config.borrow().restore_session)
        .build();
    {
        let cfg = config.clone();
        restore_row.connect_active_notify(move |row| {
            cfg.borrow_mut().restore_session = row.is_active();
            let _ = cfg.borrow().save();
        });
    }
    behavior_group.add(&restore_row);

    let confirm_row = adw::SwitchRow::builder()
        .title("Confirm Closing Active Process")
        .active(config.borrow().confirm_close_running)
        .build();
    {
        let cfg = config.clone();
        confirm_row.connect_active_notify(move |row| {
            cfg.borrow_mut().confirm_close_running = row.is_active();
            let _ = cfg.borrow().save();
        });
    }
    behavior_group.add(&confirm_row);

    let shell_row = adw::EntryRow::builder()
        .title("Custom Shell (empty = $SHELL)")
        .text(&config.borrow().custom_shell)
        .build();
    {
        let cfg = config.clone();
        shell_row.connect_changed(move |row| {
            cfg.borrow_mut().custom_shell = row.text().to_string();
            let _ = cfg.borrow().save();
        });
    }
    behavior_group.add(&shell_row);

    tweaks_page.add(&behavior_group);
    dialog.add(&tweaks_page);

    // =========================================================================
    // Page 4: Profiles
    // =========================================================================
    let profiles_page = adw::PreferencesPage::builder()
        .title("Profiles")
        .icon_name("system-users-symbolic")
        .build();

    let profiles_group = adw::PreferencesGroup::builder()
        .title("Terminal Profiles")
        .description("Launch custom shells, commands, and themes from the menu or Command Palette")
        .build();

    let add_prof_btn = gtk4::Button::builder()
        .icon_name("list-add-symbolic")
        .label("Add Profile")
        .build();
    profiles_group.set_header_suffix(Some(&add_prof_btn));

    let rebuild_profiles = {
        let group = profiles_group.clone();
        let cfg = config.clone();
        let rows: Rc<RefCell<Vec<adw::ExpanderRow>>> = Rc::new(RefCell::new(Vec::new()));
        let rec: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
        let rec_clone = rec.clone();
        let fn_impl: Rc<dyn Fn()> = Rc::new(move || {
            for r in rows.borrow_mut().drain(..) {
                group.remove(&r);
            }
            let count = cfg.borrow().profiles.len();
            for idx in 0..count {
                let prof = cfg.borrow().profiles[idx].clone();
                let exp = adw::ExpanderRow::builder()
                    .title(&prof.name)
                    .subtitle(if prof.shell.is_empty() { "Default shell" } else { &prof.shell })
                    .build();

                let name_row = adw::EntryRow::builder().title("Name").text(&prof.name).build();
                {
                    let cfg = cfg.clone();
                    let exp_c = exp.clone();
                    name_row.connect_changed(move |r| {
                        let mut c = cfg.borrow_mut();
                        if let Some(p) = c.profiles.get_mut(idx) {
                            p.name = r.text().to_string();
                            exp_c.set_title(&p.name);
                        }
                        let _ = c.save();
                    });
                }
                exp.add_row(&name_row);

                let shell_r = adw::EntryRow::builder().title("Shell / Binary").text(&prof.shell).build();
                {
                    let cfg = cfg.clone();
                    shell_r.connect_changed(move |r| {
                        let mut c = cfg.borrow_mut();
                        if let Some(p) = c.profiles.get_mut(idx) {
                            p.shell = r.text().to_string();
                        }
                        let _ = c.save();
                    });
                }
                exp.add_row(&shell_r);

                let cmd_r = adw::EntryRow::builder().title("Arguments").text(&prof.command).build();
                {
                    let cfg = cfg.clone();
                    cmd_r.connect_changed(move |r| {
                        let mut c = cfg.borrow_mut();
                        if let Some(p) = c.profiles.get_mut(idx) {
                            p.command = r.text().to_string();
                        }
                        let _ = c.save();
                    });
                }
                exp.add_row(&cmd_r);

                let dir_r = adw::EntryRow::builder().title("Working Directory").text(&prof.working_dir).build();
                {
                    let cfg = cfg.clone();
                    dir_r.connect_changed(move |r| {
                        let mut c = cfg.borrow_mut();
                        if let Some(p) = c.profiles.get_mut(idx) {
                            p.working_dir = r.text().to_string();
                        }
                        let _ = c.save();
                    });
                }
                exp.add_row(&dir_r);

                let theme_r = adw::EntryRow::builder().title("Theme ID (optional)").text(&prof.theme_id).build();
                {
                    let cfg = cfg.clone();
                    theme_r.connect_changed(move |r| {
                        let mut c = cfg.borrow_mut();
                        if let Some(p) = c.profiles.get_mut(idx) {
                            p.theme_id = r.text().to_string();
                        }
                        let _ = c.save();
                    });
                }
                exp.add_row(&theme_r);

                if count > 1 {
                    let del_btn = gtk4::Button::builder()
                        .icon_name("user-trash-symbolic")
                        .valign(gtk4::Align::Center)
                        .css_classes(["flat", "destructive-action"])
                        .tooltip_text("Delete Profile")
                        .build();
                    let cfg = cfg.clone();
                    let rec_inner = rec_clone.clone();
                    del_btn.connect_clicked(move |_| {
                        {
                            let mut c = cfg.borrow_mut();
                            if idx < c.profiles.len() {
                                c.profiles.remove(idx);
                                let _ = c.save();
                            }
                        }
                        if let Some(f) = rec_inner.borrow().as_ref() {
                            f();
                        }
                    });
                    exp.add_suffix(&del_btn);
                }

                group.add(&exp);
                rows.borrow_mut().push(exp);
            }
        });
        *rec.borrow_mut() = Some(fn_impl.clone());
        fn_impl
    };

    rebuild_profiles();
    {
        let cfg = config.clone();
        let rebuild = rebuild_profiles.clone();
        add_prof_btn.connect_clicked(move |_| {
            {
                let mut c = cfg.borrow_mut();
                let next_num = c.profiles.len() + 1;
                c.profiles.push(Profile {
                    name: format!("Profile {next_num}"),
                    shell: String::new(),
                    working_dir: String::new(),
                    theme_id: String::new(),
                    command: String::new(),
                });
                let _ = c.save();
            }
            rebuild();
        });
    }

    profiles_page.add(&profiles_group);
    dialog.add(&profiles_page);

    dialog.present(Some(parent));
}

fn show_theme_importer(
    parent: &adw::PreferencesDialog,
    config: Rc<RefCell<Config>>,
    on_apply: Rc<dyn Fn()>,
) {
    let dlg = adw::Dialog::builder()
        .title("Import Theme (Kitty / Alacritty)")
        .content_width(480)
        .content_height(380)
        .build();

    let box_v = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
    box_v.set_margin_start(14);
    box_v.set_margin_end(14);
    box_v.set_margin_top(12);
    box_v.set_margin_bottom(14);

    let name_entry = gtk4::Entry::builder()
        .placeholder_text("Theme name (e.g. Tokyo Night Storm)")
        .build();
    box_v.append(&name_entry);

    let text_view = gtk4::TextView::builder()
        .monospace(true)
        .wrap_mode(gtk4::WrapMode::WordChar)
        .vexpand(true)
        .build();
    let scroller = gtk4::ScrolledWindow::builder()
        .child(&text_view)
        .vexpand(true)
        .css_classes(["card"])
        .build();
    box_v.append(&scroller);

    let status_lbl = gtk4::Label::builder()
        .label("Paste Kitty (.conf) or Alacritty (.toml) theme contents above")
        .css_classes(["dim-label"])
        .xalign(0.0)
        .build();
    box_v.append(&status_lbl);

    let btn_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    btn_row.set_halign(gtk4::Align::End);
    let cancel_btn = gtk4::Button::builder().label("Cancel").build();
    let import_btn = gtk4::Button::builder()
        .label("Import & Apply")
        .css_classes(["suggested-action"])
        .build();
    btn_row.append(&cancel_btn);
    btn_row.append(&import_btn);
    box_v.append(&btn_row);

    {
        let dlg = dlg.clone();
        cancel_btn.connect_clicked(move |_| {
            dlg.close();
        });
    }
    {
        let dlg = dlg.clone();
        let name_entry = name_entry.clone();
        let text_view = text_view.clone();
        let status_lbl = status_lbl.clone();
        import_btn.connect_clicked(move |_| {
            let buf = text_view.buffer();
            let raw = buf.text(&buf.start_iter(), &buf.end_iter(), false);
            match Theme::import_from_text(&name_entry.text(), &raw) {
                Ok(theme) => {
                    if let Err(e) = theme.save_custom() {
                        status_lbl.set_text(&format!("Save failed: {e}"));
                        return;
                    }
                    config.borrow_mut().theme_id = theme.id.clone();
                    let _ = config.borrow().save();
                    on_apply();
                    dlg.close();
                }
                Err(e) => {
                    status_lbl.set_text(&format!("Error: {e}"));
                }
            }
        });
    }

    let tv = adw::ToolbarView::new();
    tv.add_top_bar(&adw::HeaderBar::new());
    tv.set_content(Some(&box_v));
    dlg.set_child(Some(&tv));
    dlg.present(Some(parent));
}
