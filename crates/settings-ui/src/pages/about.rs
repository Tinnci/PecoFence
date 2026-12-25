use super::super::*;
use super::primitives::*;
use pecofence_core::settings_protocol::Action;
use windows_reactor::{
    Border, Button, Grid, GridLength, StackPanel, TextBlock, ThemeBrush, View, ViewContext,
};

pub(super) fn about(
    _component: &SettingsComponent,
    view: &SettingsView,
    context: &mut ViewContext<SettingsComponent>,
) -> View {
    let icon_hidden = view
        .desktop_icons_hidden
        .unwrap_or(view.settings.hide_real_icons);
    let hero = Border::new()
        .background(ThemeBrush::CardBackground)
        .border_brush(ThemeBrush::CardStroke)
        .border_thickness(1.0)
        .corner_radius(HERO_RADIUS)
        .padding(20.0)
        .content(
            Grid::new()
                .columns([GridLength::Auto, GridLength::STAR])
                .column_spacing(16.0)
                .children((
                    tonal_icon(glyph::TILES, false),
                    StackPanel::new().grid_column(1).spacing(4.0).children((
                        TextBlock::new()
                            .text("PecoFence")
                            .font_size(22.0)
                            .font_weight(windows_reactor::FontWeight::SEMI_BOLD),
                        supporting(format!("{} {}", tr("版本"), view.version)),
                    )),
                )),
        )
        .into();

    let memory_text = view
        .memory_mb
        .map_or_else(|| tr("未知"), |value| format!("{value:.1}"));
    let environment = vec![
        Row::new(
            tr("配置路径"),
            Some(
                Button::new()
                    .content(tr("打开配置目录"))
                    .on_click(context.message(Message::RunAction(Action::OpenConfigFolder)))
                    .into(),
            ),
        )
        .icon(glyph::FOLDER)
        .description(view.config_path.display().to_string()),
        Row::new(tr("内存占用"), None)
            .icon(glyph::EQUALIZER)
            .description(format!(
                "{memory_text} MB · {} {}",
                view.item_count,
                tr("项")
            )),
    ];

    let mut icon_actions = vec![
        Button::new()
            .content(tr("修复桌面图标"))
            .on_click(context.message(Message::RunAction(Action::RepairIcons)))
            .into(),
    ];
    if !icon_hidden {
        icon_actions.push(
            Button::new()
                .content(tr("重新隐藏桌面图标"))
                .on_click(context.message(Message::RunAction(Action::HideDesktopIcons)))
                .into(),
        );
    }
    let desktop_icons = vec![
        Row::new(
            if icon_hidden {
                tr("Windows 桌面图标当前处于隐藏状态。")
            } else {
                tr("Windows 桌面图标当前处于显示状态。")
            },
            Some(buttons(icon_actions)),
        )
        .icon(if icon_hidden {
            glyph::HIDE
        } else {
            glyph::VIEW
        }),
    ];

    StackPanel::new()
        .spacing(8.0)
        .children(vec![
            hero,
            section("环境与诊断"),
            group(environment),
            section("桌面图标"),
            group(desktop_icons),
            section("许可与归属信息"),
            TextBlock::new()
                .text(tr(
                    "PecoFence 是独立发行的桌面整理工具。第三方组件与许可信息随安装包提供。",
                ))
                .text_wrapping(windows_reactor::TextWrapping::Wrap)
                .into(),
        ])
        .into()
}
