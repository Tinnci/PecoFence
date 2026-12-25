use super::super::{Message, SettingsComponent, SettingsView, pages, tr};
use super::model::{ConditionForm, ConditionKind, Draft, from_minute, operation_index};
use pecofence_core::Origin;
use pecofence_core::rules::{Cond, StrOp, TypeCategory};
use pecofence_core::settings_protocol::Action;
use std::rc::Rc;
use windows_reactor::{
    Border, Button, CheckBox, ComboBox, CornerRadius, FontWeight, Grid, GridLength,
    HorizontalAlignment, StackPanel, TextBlock, TextBox, TextWrapping, ThemeBrush, Thickness,
    ToggleSwitch, VerticalAlignment, View, ViewContext, keyed,
};

const OUTER_RADIUS: f64 = 8.0;
const EDITOR_RADIUS: f64 = 12.0;
const EDITOR_PADDING: f64 = 20.0;

fn card(content: View) -> View {
    Border::new()
        .background(ThemeBrush::CardBackground)
        .border_brush(ThemeBrush::CardStroke)
        .border_thickness(1.0)
        .corner_radius(CornerRadius::new(
            OUTER_RADIUS,
            OUTER_RADIUS,
            OUTER_RADIUS,
            OUTER_RADIUS,
        ))
        .padding(Thickness {
            left: 16.0,
            top: 10.0,
            right: 16.0,
            bottom: 10.0,
        })
        .content(content)
        .into()
}

fn editor_card(content: View) -> View {
    Border::new()
        .background(ThemeBrush::CardBackground)
        .border_brush(ThemeBrush::CardStroke)
        .border_thickness(1.0)
        .corner_radius(CornerRadius::new(
            EDITOR_RADIUS,
            EDITOR_RADIUS,
            EDITOR_RADIUS,
            EDITOR_RADIUS,
        ))
        .padding(Thickness {
            left: EDITOR_PADDING,
            top: EDITOR_PADDING,
            right: EDITOR_PADDING,
            bottom: EDITOR_PADDING,
        })
        .content(content)
        .into()
}

fn supporting(text: impl AsRef<str>) -> View {
    TextBlock::new()
        .text(text.as_ref())
        .font_size(12.0)
        .opacity(0.72)
        .text_wrapping(TextWrapping::Wrap)
        .into()
}

pub(crate) fn view(
    component: &SettingsComponent,
    projected: &SettingsView,
    context: &mut ViewContext<SettingsComponent>,
) -> View {
    let draft = component.rule_draft.as_ref();
    let enabled = projected.writable;
    let targets = projected
        .contents
        .iter()
        .filter(|content| content.is_collection)
        .map(|content| content.title.clone())
        .collect::<Vec<_>>();
    let target_index = draft.and_then(|draft| draft.target).and_then(|target| {
        (0..targets.len()).find(|index| component.collection_target(*index) == Some(target))
    });
    let mut rows = vec![
        pages::section("自动整理"),
        View::from(pages::switch(
            "有新项目时自动归类",
            projected.rules.keep_updated,
            enabled,
            context.callback(Message::KeepUpdated),
        )),
        card(
            StackPanel::new()
                .spacing(10.0)
                .children((
                    ComboBox::new()
                        .width(320.0)
                        .horizontal_alignment(HorizontalAlignment::Left)
                        .header(tr("默认目标"))
                        .items_source(targets.clone())
                        .selected_index((0..targets.len()).find(|i| {
                            component.collection_target(*i) == Some(projected.rules.default_target)
                        }))
                        .is_enabled(enabled && !targets.is_empty())
                        .on_selection_changed(context.callback(Message::DefaultTarget)),
                    Button::new()
                        .content(tr("立即应用规则"))
                        .horizontal_alignment(HorizontalAlignment::Left)
                        .is_enabled(enabled)
                        .on_click(context.message(Message::RunAction(Action::ApplyRules))),
                ))
                .into(),
        ),
        pages::section("快速添加内置模板"),
    ];
    let templates = [
        ("images", "图片"),
        ("music", "音乐"),
        ("video", "视频"),
        ("archives", "压缩包"),
        ("installers", "安装包"),
        ("cleanup", "待清理"),
    ];
    let template_rows = templates
        .chunks(3)
        .map(|chunk| {
            Grid::new()
                .columns([GridLength::STAR, GridLength::STAR, GridLength::STAR])
                .column_spacing(8.0)
                .children(
                    chunk
                        .iter()
                        .enumerate()
                        .map(|(col, (key, title))| {
                            Button::new()
                                .grid_column(col as i32)
                                .content(tr(title))
                                .horizontal_alignment(HorizontalAlignment::Stretch)
                                .is_enabled(
                                    enabled
                                        && !projected
                                            .rules
                                            .list
                                            .iter()
                                            .any(|rule| rule.template.as_deref() == Some(*key)),
                                )
                                .on_click(context.message(Message::RunAction(Action::AddTemplate {
                                    template: (*key).into(),
                                })))
                                .into()
                        })
                        .collect::<Vec<_>>(),
                )
                .into()
        })
        .collect::<Vec<_>>();
    rows.push(
        StackPanel::new()
            .spacing(8.0)
            .children(template_rows)
            .into(),
    );
    rows.push(pages::section("规则列表"));
    if projected.rules.list.is_empty() {
        rows.push(card(
            StackPanel::new()
                .spacing(4.0)
                .children((
                    TextBlock::new()
                        .text(tr("暂无整理规则"))
                        .font_size(14.0)
                        .font_weight(FontWeight::SEMI_BOLD),
                    supporting(tr("可点击上方内置模板快速添加，或点击下方「新建规则」手动创建。")),
                ))
                .into(),
        ));
    } else {
        let condition_separator = tr(" 且 ");
        rows.push(
            StackPanel::new()
                .spacing(8.0)
                .keyed_children(projected.rules.list.iter().enumerate().map(|(index, rule)| {
                    let up = (index > 0).then(|| projected.rules.list[index - 1].id);
                    let down = projected.rules.list.get(index + 2).map(|rule| rule.id);
                    let conditions_text = rule
                        .all_of
                        .iter()
                        .map(condition_label)
                        .collect::<Vec<_>>()
                        .join(&condition_separator);
                    keyed(
                        rule.id.to_string(),
                        card(
                            StackPanel::new()
                                .spacing(8.0)
                                .children((
                                    Grid::new()
                                        .columns([GridLength::STAR, GridLength::Auto])
                                        .column_spacing(12.0)
                                        .children((
                                            StackPanel::new().spacing(4.0).children((
                                                TextBlock::new()
                                                    .text(rule.name.clone())
                                                    .font_size(14.0)
                                                    .font_weight(FontWeight::SEMI_BOLD)
                                                    .text_wrapping(TextWrapping::Wrap),
                                                supporting(conditions_text),
                                            )),
                                            ToggleSwitch::new()
                                                .grid_column(1)
                                                .vertical_alignment(VerticalAlignment::Center)
                                                .automation_name(tr("启用"))
                                                .is_on(rule.enabled)
                                                .is_enabled(enabled)
                                                .on_toggled(context.callback({
                                                    let id = rule.id;
                                                    move |value| Message::RuleEnabled(id, value)
                                                })),
                                        )),
                                    StackPanel::new()
                                        .orientation(windows_reactor::Orientation::Horizontal)
                                        .spacing(4.0)
                                        .children((
                                            Button::new()
                                                .content(tr("编辑"))
                                                .is_enabled(
                                                    enabled && component.rule_draft.is_none(),
                                                )
                                                .on_click(
                                                    context.message(Message::RuleEdit(rule.id)),
                                                ),
                                            Button::new()
                                                .content(tr("上移"))
                                                .is_enabled(enabled && up.is_some())
                                                .on_click(
                                                    context.message(Message::RuleMove(rule.id, up)),
                                                ),
                                            Button::new()
                                                .content(tr("下移"))
                                                .is_enabled(
                                                    enabled
                                                        && index + 1 < projected.rules.list.len(),
                                                )
                                                .on_click(
                                                    context
                                                        .message(Message::RuleMove(rule.id, down)),
                                                ),
                                            Button::new()
                                                .content(tr("删除"))
                                                .is_enabled(enabled)
                                                .on_click(
                                                    context.message(Message::RuleDelete(rule.id)),
                                                ),
                                        )),
                                ))
                                .into(),
                        ),
                    )
                }))
                .into(),
        );
    }
    rows.push(
        Button::new()
            .content(tr("新建规则"))
            .is_enabled(enabled && component.rule_draft.is_none())
            .on_click(context.message(Message::RuleNew))
            .into(),
    );
    if let Some(draft) = draft {
        rows.push(editor_view(draft, &targets, target_index, enabled, context));
    }
    StackPanel::new().spacing(12.0).children(rows).into()
}

fn editor_view(
    draft: &Draft,
    targets: &[String],
    target_index: Option<usize>,
    enabled: bool,
    context: &mut ViewContext<SettingsComponent>,
) -> View {
    let mut rows = vec![
        TextBlock::new()
            .text(if draft.rule_id.is_some() {
                tr("编辑规则")
            } else {
                tr("新建规则")
            })
            .font_size(20.0)
            .font_weight(FontWeight::SEMI_BOLD)
            .automation_heading_level(windows_reactor::AutomationHeadingLevel::Level2)
            .into(),
        TextBox::new()
            .text(draft.name.clone())
            .header(tr("规则名称"))
            .placeholder_text(tr("例如：归类图片文件"))
            .is_enabled(enabled)
            .on_text_changed(
                context.callback(|value: Rc<str>| Message::RuleName(value.to_string())),
            )
            .into(),
        ComboBox::new()
            .width(320.0)
            .horizontal_alignment(HorizontalAlignment::Left)
            .header(tr("目标文件集合"))
            .items_source(targets.iter().cloned())
            .selected_index(target_index)
            .is_enabled(enabled)
            .on_selection_changed(context.callback(Message::RuleTarget))
            .into(),
        CheckBox::new()
            .content(tr("启用此规则"))
            .is_checked(draft.enabled)
            .is_enabled(enabled)
            .on_is_checked_changed(context.callback(|value: Option<bool>| {
                Message::RuleEnabledDraft(value.unwrap_or(false))
            }))
            .into(),
        ComboBox::new()
            .width(320.0)
            .horizontal_alignment(HorizontalAlignment::Left)
            .header(tr("条件类型"))
            .items_source(ConditionKind::ALL.iter().map(|kind| tr(kind.label())))
            .selected_index(Some(draft.form.kind.index()))
            .is_enabled(enabled)
            .on_selection_changed(
                context.callback(|index: Option<usize>| Message::ConditionKind(index.unwrap_or(0))),
            )
            .into(),
    ];
    rows.extend(form_fields(&draft.form, enabled, context));
    rows.push(
        Button::new()
            .content(if draft.editing_condition.is_some() {
                tr("更新条件")
            } else {
                tr("添加 AND 条件")
            })
            .is_enabled(enabled)
            .on_click(context.message(Message::AddCondition))
            .into(),
    );
    rows.push(supporting(tr(
        "所有条件都必须满足；每条规则支持 1–32 个 AND 条件。",
    )));
    rows.push(
        StackPanel::new()
            .spacing(6.0)
            .keyed_children(draft.conditions.iter().map(|entry| {
                keyed(
                    entry.id.to_string(),
                    Grid::new()
                        .columns([GridLength::STAR, GridLength::Auto])
                        .column_spacing(12.0)
                        .children((
                            TextBlock::new()
                                .text(condition_label(&entry.condition))
                                .text_wrapping(TextWrapping::Wrap)
                                .vertical_alignment(VerticalAlignment::Center),
                            StackPanel::new()
                                .grid_column(1)
                                .orientation(windows_reactor::Orientation::Horizontal)
                                .spacing(6.0)
                                .vertical_alignment(VerticalAlignment::Center)
                                .children((
                                    Button::new()
                                        .content(tr("编辑条件"))
                                        .is_enabled(enabled)
                                        .on_click(
                                            context.message(Message::EditCondition(entry.id)),
                                        ),
                                    Button::new()
                                        .content(tr("删除条件"))
                                        .is_enabled(enabled)
                                        .on_click(
                                            context.message(Message::RemoveCondition(entry.id)),
                                        ),
                                )),
                        )),
                )
            }))
            .into(),
    );
    rows.push(
        StackPanel::new()
            .orientation(windows_reactor::Orientation::Horizontal)
            .spacing(8.0)
            .children((
                Button::new()
                    .content(if draft.rule_id.is_some() {
                        tr("保存规则")
                    } else {
                        tr("添加规则")
                    })
                    .is_enabled(enabled && !draft.needs_review)
                    .on_click(context.message(Message::SaveRule)),
                Button::new()
                    .content(tr("取消编辑"))
                    .on_click(context.message(Message::CancelRule)),
            ))
            .into(),
    );
    editor_card(StackPanel::new().spacing(12.0).children(rows).into())
}

fn form_fields(
    form: &ConditionForm,
    enabled: bool,
    context: &mut ViewContext<SettingsComponent>,
) -> Vec<View> {
    match form.kind {
        ConditionKind::Type => type_checkboxes(&form.types, enabled, context),
        ConditionKind::CreatedWeekday => weekday_checkboxes(&form.weekdays, enabled, context),
        ConditionKind::Name | ConditionKind::ShortcutTarget => {
            let placeholder = if form.kind == ConditionKind::Name {
                "例如：报告、invoice"
            } else {
                "例如：steam.exe、Documents"
            };
            vec![
                ComboBox::new()
                    .width(320.0)
                    .horizontal_alignment(HorizontalAlignment::Left)
                    .header(tr("匹配方式"))
                    .items_source([
                        tr("包含"),
                        tr("不包含"),
                        tr("开头是"),
                        tr("结尾是"),
                        tr("等于"),
                    ])
                    .selected_index(Some(operation_index(form.operation)))
                    .is_enabled(enabled)
                    .on_selection_changed(context.callback(|index: Option<usize>| {
                        Message::ConditionOperation(index.unwrap_or(0))
                    }))
                    .into(),
                text_field(
                    &form.text,
                    "条件值",
                    placeholder,
                    enabled,
                    context.callback(|v: Rc<str>| Message::ConditionText(v.to_string())),
                ),
            ]
        }
        ConditionKind::Extension => vec![text_field(
            &form.text,
            "值（多个项目用逗号分隔）",
            "例如：png, jpg, webp",
            enabled,
            context.callback(|v: Rc<str>| Message::ConditionText(v.to_string())),
        )],
        ConditionKind::ExactName => vec![text_field(
            &form.text,
            "值（多个项目用逗号分隔）",
            "例如：README.md, todo.txt",
            enabled,
            context.callback(|v: Rc<str>| Message::ConditionText(v.to_string())),
        )],
        ConditionKind::Glob => vec![text_field(
            &form.text,
            "值（多个项目用逗号分隔）",
            "例如：IMG_*.jpg, *.tmp",
            enabled,
            context.callback(|v: Rc<str>| Message::ConditionText(v.to_string())),
        )],
        ConditionKind::FoldersOnly | ConditionKind::FilesOnly => {
            vec![supporting(tr("此条件不需要其他输入。"))]
        }
        ConditionKind::SizeMb => vec![
            text_field(
                &form.minimum,
                "最小 MB（可留空）",
                "例如：10",
                enabled,
                context.callback(|v: Rc<str>| Message::ConditionMinimum(v.to_string())),
            ),
            text_field(
                &form.maximum,
                "最大 MB（可留空）",
                "例如：500",
                enabled,
                context.callback(|v: Rc<str>| Message::ConditionMaximum(v.to_string())),
            ),
        ],
        ConditionKind::CreatedTime => vec![
            text_field(
                &form.time_from,
                "开始时间（HH:MM）",
                "例如：18:00",
                enabled,
                context.callback(|v: Rc<str>| Message::ConditionFrom(v.to_string())),
            ),
            text_field(
                &form.time_to,
                "结束时间（HH:MM）",
                "例如：06:00",
                enabled,
                context.callback(|v: Rc<str>| Message::ConditionTo(v.to_string())),
            ),
            supporting(tr("结束时间早于开始时间表示跨越午夜。")),
        ],
        ConditionKind::Origin => {
            vec![
                ComboBox::new()
                    .width(320.0)
                    .horizontal_alignment(HorizontalAlignment::Left)
                    .header(tr("来源"))
                    .items_source([tr("用户桌面"), tr("公共桌面"), tr("系统项目")])
                    .selected_index(Some(match form.origin {
                        Origin::UserDesktop => 0,
                        Origin::PublicDesktop => 1,
                        Origin::Namespace => 2,
                    }))
                    .is_enabled(enabled)
                    .on_selection_changed(context.callback(|index: Option<usize>| {
                        Message::ConditionOrigin(index.unwrap_or(0))
                    }))
                    .into(),
            ]
        }
        ConditionKind::IdleDays => vec![text_field(
            &form.idle_days,
            "至少闲置天数",
            "例如：30",
            enabled,
            context.callback(|v: Rc<str>| Message::ConditionIdle(v.to_string())),
        )],
    }
}

fn type_checkboxes(
    selected: &[TypeCategory],
    enabled: bool,
    context: &mut ViewContext<SettingsComponent>,
) -> Vec<View> {
    type_categories()
        .iter()
        .map(|(category, label)| {
            let category = *category;
            CheckBox::new()
                .content(tr(label))
                .is_checked(selected.contains(&category))
                .is_enabled(enabled)
                .on_is_checked_changed(context.callback(move |value: Option<bool>| {
                    Message::ConditionType(category, value.unwrap_or(false))
                }))
                .into()
        })
        .collect()
}

fn weekday_checkboxes(
    selected: &[u8],
    enabled: bool,
    context: &mut ViewContext<SettingsComponent>,
) -> Vec<View> {
    ["周一", "周二", "周三", "周四", "周五", "周六", "周日"]
        .into_iter()
        .enumerate()
        .map(|(index, label)| {
            let day = index as u8;
            CheckBox::new()
                .content(tr(label))
                .is_checked(selected.contains(&day))
                .is_enabled(enabled)
                .on_is_checked_changed(context.callback(move |value: Option<bool>| {
                    Message::ConditionWeekday(day, value.unwrap_or(false))
                }))
                .into()
        })
        .collect()
}

fn text_field(
    value: &str,
    label: &'static str,
    placeholder: &'static str,
    enabled: bool,
    callback: windows_reactor::Callback<Rc<str>>,
) -> View {
    TextBox::new()
        .text(value)
        .header(tr(label))
        .placeholder_text(tr(placeholder))
        .is_enabled(enabled)
        .on_text_changed(callback)
        .into()
}

fn type_categories() -> [(TypeCategory, &'static str); 9] {
    [
        (TypeCategory::Programs, "程序"),
        (TypeCategory::Shortcuts, "快捷方式"),
        (TypeCategory::Folders, "文件夹"),
        (TypeCategory::Documents, "文档"),
        (TypeCategory::Images, "图片"),
        (TypeCategory::Music, "音乐"),
        (TypeCategory::Video, "视频"),
        (TypeCategory::Archives, "压缩包"),
        (TypeCategory::Installers, "安装包"),
    ]
}

fn condition_label(condition: &Cond) -> String {
    match condition {
        Cond::Type(values) => format!(
            "{}{}",
            tr("类型："),
            values
                .iter()
                .map(|value| type_name(*value))
                .collect::<Vec<_>>()
                .join("、")
        ),
        Cond::Ext(values) => format!("{}{}", tr("扩展名："), values.join(", ")),
        Cond::ExactName(values) => format!("{}{}", tr("文件名："), values.join(", ")),
        Cond::Name { op, value } => format!("{} {} “{}”", tr("名称"), operation_label(*op), value),
        Cond::Glob(value) => format!("{}{}", tr("通配符："), value),
        Cond::ShortcutTarget { op, value } => format!(
            "{} {} “{}”",
            tr("快捷方式目标"),
            operation_label(*op),
            value
        ),
        Cond::FoldersOnly => tr("仅文件夹"),
        Cond::FilesOnly => tr("仅文件"),
        Cond::SizeMb { min, max } => format!(
            "{} {}{}",
            tr("大小 MB"),
            min.map_or_else(|| "≥ —".into(), |v| format!("≥ {v}")),
            max.map_or_else(String::new, |v| format!("，≤ {v}"))
        ),
        Cond::CreatedTime { from_min, to_min } => format!(
            "{} {}–{}",
            tr("创建时间"),
            from_minute(*from_min),
            from_minute(*to_min)
        ),
        Cond::CreatedWeekday(days) => format!(
            "{} {}",
            tr("创建星期"),
            days.iter()
                .map(
                    |day| tr(["周一", "周二", "周三", "周四", "周五", "周六", "周日"]
                        .get(*day as usize)
                        .copied()
                        .unwrap_or("?"))
                )
                .collect::<Vec<_>>()
                .join("、")
        ),
        Cond::Origin(origin) => format!("{}{}", tr("来源："), origin_label(*origin)),
        Cond::IdleDays { min } => format!("{} {} {}", tr("闲置至少"), min, tr("天")),
    }
}

fn type_name(value: TypeCategory) -> String {
    tr(type_categories()
        .iter()
        .find(|(category, _)| *category == value)
        .map(|(_, name)| *name)
        .unwrap_or("?"))
}
fn origin_label(value: Origin) -> String {
    tr(match value {
        Origin::UserDesktop => "用户桌面",
        Origin::PublicDesktop => "公共桌面",
        Origin::Namespace => "系统项目",
    })
}
fn operation_label(value: StrOp) -> String {
    tr(match value {
        StrOp::Contains => "包含",
        StrOp::NotContains => "不包含",
        StrOp::StartsWith => "开头是",
        StrOp::EndsWith => "结尾是",
        StrOp::Is => "等于",
    })
}
