use super::super::tr;
use pecofence_core::Origin;
use pecofence_core::rules::{Class, Cond, Rule, StrOp, Target, TypeCategory};
use pecofence_core::settings_protocol::DocumentStamp;
use uuid::Uuid;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::settings_host) enum ConditionKind {
    #[default]
    Type,
    Extension,
    ExactName,
    Name,
    Glob,
    ShortcutTarget,
    FoldersOnly,
    FilesOnly,
    SizeMb,
    CreatedTime,
    CreatedWeekday,
    Origin,
    IdleDays,
}

impl ConditionKind {
    pub(super) const ALL: [Self; 13] = [
        Self::Type,
        Self::Extension,
        Self::ExactName,
        Self::Name,
        Self::Glob,
        Self::ShortcutTarget,
        Self::FoldersOnly,
        Self::FilesOnly,
        Self::SizeMb,
        Self::CreatedTime,
        Self::CreatedWeekday,
        Self::Origin,
        Self::IdleDays,
    ];
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Type => "文件类型",
            Self::Extension => "扩展名",
            Self::ExactName => "名称恰好匹配",
            Self::Name => "名称条件",
            Self::Glob => "通配符",
            Self::ShortcutTarget => "快捷方式目标",
            Self::FoldersOnly => "仅文件夹",
            Self::FilesOnly => "仅文件",
            Self::SizeMb => "大小范围（MB）",
            Self::CreatedTime => "创建时间段",
            Self::CreatedWeekday => "创建星期",
            Self::Origin => "来源",
            Self::IdleDays => "闲置天数",
        }
    }
    pub(in crate::settings_host) fn from_index(index: usize) -> Self {
        Self::ALL.get(index).copied().unwrap_or_default()
    }
    pub(super) fn index(self) -> usize {
        Self::ALL.iter().position(|item| *item == self).unwrap_or(0)
    }
}

#[derive(Clone, Debug)]
pub(in crate::settings_host) struct ConditionEntry {
    pub id: Uuid,
    pub condition: Cond,
}

#[derive(Clone, Debug)]
pub(in crate::settings_host) struct ConditionForm {
    pub kind: ConditionKind,
    pub text: String,
    pub operation: StrOp,
    pub types: Vec<TypeCategory>,
    pub weekdays: Vec<u8>,
    pub origin: Origin,
    pub minimum: String,
    pub maximum: String,
    pub time_from: String,
    pub time_to: String,
    pub idle_days: String,
}

impl Default for ConditionForm {
    fn default() -> Self {
        Self {
            kind: ConditionKind::Type,
            text: String::new(),
            operation: StrOp::Contains,
            types: vec![],
            weekdays: vec![],
            origin: Origin::UserDesktop,
            minimum: String::new(),
            maximum: String::new(),
            time_from: "18:00".into(),
            time_to: "06:00".into(),
            idle_days: "30".into(),
        }
    }
}

impl ConditionForm {
    pub(in crate::settings_host) fn reset_values(&mut self) {
        let kind = self.kind;
        *self = Self {
            kind,
            ..Self::default()
        };
    }
    pub(in crate::settings_host) fn set_operation_index(&mut self, index: usize) {
        self.operation = operation_at(index);
    }
    pub(in crate::settings_host) fn set_origin_index(&mut self, index: usize) {
        self.origin = match index {
            1 => Origin::PublicDesktop,
            2 => Origin::Namespace,
            _ => Origin::UserDesktop,
        };
    }
    fn from_condition(condition: &Cond) -> Self {
        let mut form = Self::default();
        match condition {
            Cond::Type(values) => {
                form.kind = ConditionKind::Type;
                form.types = values.clone();
            }
            Cond::Ext(values) => {
                form.kind = ConditionKind::Extension;
                form.text = values.join(", ");
            }
            Cond::ExactName(values) => {
                form.kind = ConditionKind::ExactName;
                form.text = values.join(", ");
            }
            Cond::Name { op, value } => {
                form.kind = ConditionKind::Name;
                form.operation = *op;
                form.text = value.clone();
            }
            Cond::Glob(value) => {
                form.kind = ConditionKind::Glob;
                form.text = value.clone();
            }
            Cond::ShortcutTarget { op, value } => {
                form.kind = ConditionKind::ShortcutTarget;
                form.operation = *op;
                form.text = value.clone();
            }
            Cond::FoldersOnly => form.kind = ConditionKind::FoldersOnly,
            Cond::FilesOnly => form.kind = ConditionKind::FilesOnly,
            Cond::SizeMb { min, max } => {
                form.kind = ConditionKind::SizeMb;
                form.minimum = min.map_or_else(String::new, |v| v.to_string());
                form.maximum = max.map_or_else(String::new, |v| v.to_string());
            }
            Cond::CreatedTime { from_min, to_min } => {
                form.kind = ConditionKind::CreatedTime;
                form.time_from = from_minute(*from_min);
                form.time_to = from_minute(*to_min);
            }
            Cond::CreatedWeekday(values) => {
                form.kind = ConditionKind::CreatedWeekday;
                form.weekdays = values.clone();
            }
            Cond::Origin(origin) => {
                form.kind = ConditionKind::Origin;
                form.origin = *origin;
            }
            Cond::IdleDays { min } => {
                form.kind = ConditionKind::IdleDays;
                form.idle_days = min.to_string();
            }
        }
        form
    }
    pub(in crate::settings_host) fn to_condition(&self) -> Result<Cond, String> {
        let split = |value: &str| {
            value
                .split(|ch: char| ch == ',' || ch == '，' || ch.is_whitespace())
                .map(str::trim)
                .filter(|item| !item.is_empty())
                .map(str::to_owned)
                .collect::<Vec<_>>()
        };
        match self.kind {
            ConditionKind::Type if !self.types.is_empty() => Ok(Cond::Type(self.types.clone())),
            ConditionKind::Type => Err(tr("请选择至少一种文件类型。")),
            ConditionKind::Extension => {
                let values = split(&self.text)
                    .into_iter()
                    .map(|value| value.strip_prefix('.').unwrap_or(&value).to_owned())
                    .collect::<Vec<_>>();
                if values.is_empty() {
                    Err(tr("请输入一个或多个扩展名。"))
                } else {
                    Ok(Cond::Ext(values))
                }
            }
            ConditionKind::ExactName => {
                let values = split(&self.text);
                if values.is_empty() {
                    Err(tr("请输入完整文件名。"))
                } else {
                    Ok(Cond::ExactName(values))
                }
            }
            ConditionKind::Name if !self.text.trim().is_empty() => Ok(Cond::Name {
                op: self.operation,
                value: self.text.trim().to_owned(),
            }),
            ConditionKind::Name => Err(tr("请输入名称条件值。")),
            ConditionKind::Glob if !self.text.trim().is_empty() => {
                Ok(Cond::Glob(self.text.trim().into()))
            }
            ConditionKind::Glob => Err(tr("请输入通配符模式。")),
            ConditionKind::ShortcutTarget if !self.text.trim().is_empty() => {
                Ok(Cond::ShortcutTarget {
                    op: self.operation,
                    value: self.text.trim().into(),
                })
            }
            ConditionKind::ShortcutTarget => Err(tr("请输入快捷方式目标条件值。")),
            ConditionKind::FoldersOnly => Ok(Cond::FoldersOnly),
            ConditionKind::FilesOnly => Ok(Cond::FilesOnly),
            ConditionKind::SizeMb => {
                let min = parse_number(&self.minimum)?;
                let max = parse_number(&self.maximum)?;
                if min.is_none() && max.is_none() {
                    return Err(tr("请至少填写一个大小边界。"));
                }
                if min.zip(max).is_some_and(|(min, max)| min > max) {
                    return Err(tr("最大大小不能小于最小大小。"));
                }
                Ok(Cond::SizeMb { min, max })
            }
            ConditionKind::CreatedTime => Ok(Cond::CreatedTime {
                from_min: parse_time(&self.time_from)?,
                to_min: parse_time(&self.time_to)?,
            }),
            ConditionKind::CreatedWeekday if !self.weekdays.is_empty() => {
                Ok(Cond::CreatedWeekday(self.weekdays.clone()))
            }
            ConditionKind::CreatedWeekday => Err(tr("请选择至少一个星期。")),
            ConditionKind::Origin => Ok(Cond::Origin(self.origin)),
            ConditionKind::IdleDays => {
                let min = self
                    .idle_days
                    .trim()
                    .parse::<u32>()
                    .ok()
                    .filter(|v| *v > 0)
                    .ok_or_else(|| tr("闲置天数必须是大于 0 的整数。"))?;
                Ok(Cond::IdleDays { min })
            }
        }
    }
}

pub(in crate::settings_host) struct Draft {
    pub token: Uuid,
    pub generation: Uuid,
    pub base: DocumentStamp,
    pub rule_id: Option<Uuid>,
    pub name: String,
    pub enabled: bool,
    pub target: Option<Target>,
    pub conditions: Vec<ConditionEntry>,
    pub form: ConditionForm,
    pub editing_condition: Option<Uuid>,
    pub needs_review: bool,
    pub dirty: bool,
    pub submitted: Option<DocumentStamp>,
    priority_class: Class,
}

impl Draft {
    pub(in crate::settings_host) fn new(base: DocumentStamp) -> Self {
        Self {
            token: Uuid::new_v4(),
            generation: Uuid::new_v4(),
            base,
            rule_id: None,
            name: String::new(),
            enabled: true,
            target: None,
            conditions: vec![],
            form: ConditionForm::default(),
            editing_condition: None,
            needs_review: false,
            dirty: true,
            submitted: None,
            priority_class: Class::Custom,
        }
    }
    pub(in crate::settings_host) fn edit(base: DocumentStamp, rule: &Rule) -> Self {
        Self {
            token: Uuid::new_v4(),
            generation: Uuid::new_v4(),
            base,
            rule_id: Some(rule.id),
            name: rule.name.clone(),
            enabled: rule.enabled,
            target: Some(rule.target),
            conditions: rule
                .all_of
                .iter()
                .cloned()
                .map(|condition| ConditionEntry {
                    id: Uuid::new_v4(),
                    condition,
                })
                .collect(),
            form: ConditionForm::default(),
            editing_condition: None,
            needs_review: false,
            dirty: false,
            submitted: None,
            priority_class: rule.priority_class,
        }
    }
    pub(in crate::settings_host) fn touch(&mut self) {
        self.dirty = true;
        self.submitted = None;
        self.generation = Uuid::new_v4();
    }
    pub(in crate::settings_host) fn mark_submitted(
        &mut self,
        generation: Uuid,
        stamp: DocumentStamp,
    ) {
        if self.generation == generation {
            self.submitted = Some(stamp);
        } else {
            self.needs_review = true;
        }
    }
    pub(in crate::settings_host) fn accept_creation(&mut self, id: Uuid, priority_class: Class) {
        self.rule_id = Some(id);
        self.priority_class = priority_class;
    }
    pub(in crate::settings_host) fn priority_class(&self) -> Class {
        if self.rule_id.is_some() {
            return self.priority_class;
        }
        let conditions = self
            .conditions
            .iter()
            .map(|item| item.condition.clone())
            .collect();
        Rule::new(&self.name, self.target.unwrap_or(Target::Inbox), conditions).priority_class
    }
    pub(in crate::settings_host) fn upsert_condition(&mut self, condition: Cond) {
        if let Some(id) = self.editing_condition.take()
            && let Some(existing) = self.conditions.iter_mut().find(|item| item.id == id)
        {
            existing.condition = condition;
            return;
        }
        self.conditions.push(ConditionEntry {
            id: Uuid::new_v4(),
            condition,
        });
    }
    pub(in crate::settings_host) fn edit_condition(&mut self, id: Uuid) {
        if let Some(item) = self.conditions.iter().find(|item| item.id == id) {
            self.form = ConditionForm::from_condition(&item.condition);
            self.editing_condition = Some(id);
        }
    }
}

fn operation_at(index: usize) -> StrOp {
    match index {
        1 => StrOp::NotContains,
        2 => StrOp::StartsWith,
        3 => StrOp::EndsWith,
        4 => StrOp::Is,
        _ => StrOp::Contains,
    }
}
pub(super) fn operation_index(value: StrOp) -> usize {
    match value {
        StrOp::Contains => 0,
        StrOp::NotContains => 1,
        StrOp::StartsWith => 2,
        StrOp::EndsWith => 3,
        StrOp::Is => 4,
    }
}
fn parse_number(value: &str) -> Result<Option<f64>, String> {
    if value.trim().is_empty() {
        return Ok(None);
    }
    value
        .trim()
        .parse::<f64>()
        .ok()
        .filter(|number| number.is_finite() && *number >= 0.0)
        .map(Some)
        .ok_or_else(|| tr("大小必须是大于或等于 0 的有效数字。"))
}
fn parse_time(value: &str) -> Result<u16, String> {
    let (hour, minute) = value
        .split_once(':')
        .ok_or_else(|| tr("时间格式应为 HH:MM。"))?;
    let hour = hour
        .parse::<u16>()
        .ok()
        .filter(|v| *v < 24)
        .ok_or_else(|| tr("小时必须在 00 至 23 之间。"))?;
    let minute = minute
        .parse::<u16>()
        .ok()
        .filter(|v| *v < 60)
        .ok_or_else(|| tr("分钟必须在 00 至 59 之间。"))?;
    Ok(hour * 60 + minute)
}
pub(super) fn from_minute(value: u16) -> String {
    format!("{:02}:{:02}", value / 60, value % 60)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn condition_forms_roundtrip_every_condition_variant() {
        let values = vec![
            Cond::Type(vec![TypeCategory::Images, TypeCategory::Folders]),
            Cond::Ext(vec!["png".into(), "jpg".into()]),
            Cond::ExactName(vec!["todo.txt".into(), "notes.md".into()]),
            Cond::Name {
                op: StrOp::NotContains,
                value: "backup".into(),
            },
            Cond::Glob("*.png".into()),
            Cond::ShortcutTarget {
                op: StrOp::StartsWith,
                value: "steam".into(),
            },
            Cond::FoldersOnly,
            Cond::FilesOnly,
            Cond::SizeMb {
                min: Some(1.5),
                max: Some(99.0),
            },
            Cond::CreatedTime {
                from_min: 1080,
                to_min: 360,
            },
            Cond::CreatedWeekday(vec![0, 2, 6]),
            Cond::Origin(Origin::Namespace),
            Cond::IdleDays { min: 30 },
        ];
        for condition in values {
            assert_eq!(
                ConditionForm::from_condition(&condition)
                    .to_condition()
                    .unwrap(),
                condition
            );
        }
    }
    #[test]
    fn ranges_times_and_empty_conditions_are_validated_before_submit() {
        let mut form = ConditionForm {
            kind: ConditionKind::SizeMb,
            ..ConditionForm::default()
        };
        form.minimum = "5".into();
        form.maximum = "1".into();
        assert!(form.to_condition().is_err());
        form.kind = ConditionKind::CreatedTime;
        form.time_from = "24:00".into();
        assert!(form.to_condition().is_err());
        form.kind = ConditionKind::Type;
        form.types.clear();
        assert!(form.to_condition().is_err());
    }
    #[test]
    fn drafts_keep_document_identity() {
        let stamp = DocumentStamp {
            workspace: Uuid::new_v4(),
            revision: 9,
        };
        let draft = Draft::new(stamp);
        assert_eq!(draft.base, stamp);
        assert!(draft.dirty && !draft.needs_review);
    }
}
