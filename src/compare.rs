//! Side-by-side comparison of the accounts in one report.
//!
//! Both the CLI table and the web comparison tab render this same structure, so
//! the two views cannot disagree about which account has which number.
//!
//! Every cell holds a string exactly as the report holds it. A cell the report
//! does not carry stays empty here and is rendered as a dash; nothing is filled
//! in, and no arithmetic is done that the report did not already do.

use crate::model::Report;

pub struct Comparison {
    /// One entry per account, in report order.
    pub columns: Vec<String>,
    /// Secondary label per column (the account's email when known), so two
    /// rows with unhelpful labels are still distinguishable.
    pub notes: Vec<String>,
    pub rows: Vec<ComparisonRow>,
}

pub struct ComparisonRow {
    pub group: &'static str,
    pub label: String,
    pub values: Vec<String>,
}

impl Comparison {
    pub fn render_text(&self) -> String {
        if self.columns.is_empty() {
            return String::new();
        }

        // Widths are computed from all content, so nothing is clipped and the
        // columns line up regardless of how long an id happens to be.
        let name_w = self
            .rows
            .iter()
            .map(|r| display_width(&r.label))
            .max()
            .unwrap_or(0)
            .max(7);
        let col_w: Vec<usize> = (0..self.columns.len())
            .map(|i| {
                self.rows
                    .iter()
                    .map(|r| display_width(cell(&r.values, i)))
                    .max()
                    .unwrap_or(0)
                    .max(display_width(&self.columns[i]))
            })
            .collect();

        let mut out = String::new();
        let mut header = pad("項目", name_w);
        for (i, column) in self.columns.iter().enumerate() {
            header.push_str("  ");
            header.push_str(&pad(column, col_w[i]));
        }
        out.push_str(header.trim_end());
        out.push('\n');

        let mut underline = "─".repeat(name_w);
        for width in &col_w {
            underline.push_str("  ");
            underline.push_str(&"─".repeat(*width));
        }
        out.push_str(underline.trim_end());
        out.push('\n');

        let mut group = "";
        for row in &self.rows {
            if row.group != group {
                group = row.group;
                if !out.ends_with("\n\n") && !out.is_empty() {
                    out.push('\n');
                }
                out.push_str(&format!("[{}]", group));
                out.push('\n');
            }
            let mut line = pad(&row.label, name_w);
            for (i, width) in col_w.iter().enumerate() {
                line.push_str("  ");
                line.push_str(&pad(cell(&row.values, i), *width));
            }
            out.push_str(line.trim_end());
            out.push('\n');
        }
        out
    }
}

fn cell(values: &[String], i: usize) -> &str {
    match values.get(i) {
        Some(v) if !v.is_empty() => v.as_str(),
        _ => "—",
    }
}

/// Display width in terminal cells. Every value here is ASCII except labels,
/// which may hold a wide character; counting a CJK character as 2 keeps the
/// columns from drifting on Japanese labels.
fn display_width(s: &str) -> usize {
    s.chars()
        .map(|c| {
            let cp = c as u32;
            if (0x1100..=0x115F).contains(&cp)
                || (0x2E80..=0xA4CF).contains(&cp)
                || (0xAC00..=0xD7A3).contains(&cp)
                || (0xF900..=0xFAFF).contains(&cp)
                || (0xFE30..=0xFE6F).contains(&cp)
                || (0xFF00..=0xFF60).contains(&cp)
                || (0xFFE0..=0xFFE6).contains(&cp)
            {
                2
            } else {
                1
            }
        })
        .sum()
}

/// Pad to `width` display cells. `format!`'s width counts characters, which
/// under-pads a Japanese label by one cell per wide character and shifts every
/// column after it.
fn pad(s: &str, width: usize) -> String {
    let w = display_width(s);
    let mut out = String::from(s);
    for _ in w..width {
        out.push(' ');
    }
    out
}

/// Build the comparison for every account in the report.
pub fn build(report: &Report) -> Comparison {
    let columns: Vec<String> = report.accounts.iter().map(|a| a.label.clone()).collect();
    let notes: Vec<String> = report
        .accounts
        .iter()
        .map(|a| {
            a.identity
                .as_ref()
                .and_then(|i| i.email.clone())
                .unwrap_or_default()
        })
        .collect();

    let mut rows: Vec<ComparisonRow> = Vec::new();

    let mut push = |group: &'static str, label: &str, values: Vec<String>| {
        rows.push(ComparisonRow {
            group,
            label: label.to_string(),
            values,
        });
    };

    push(
        "status",
        "ok",
        report.accounts.iter().map(|a| bool_text(a.ok)).collect(),
    );
    push(
        "status",
        "complete",
        report
            .accounts
            .iter()
            .map(|a| bool_text(a.complete))
            .collect(),
    );
    push(
        "status",
        "取得時刻",
        report
            .accounts
            .iter()
            .map(|a| a.fetched_at.clone().unwrap_or_default())
            .collect(),
    );

    push(
        "identity",
        "email",
        report
            .accounts
            .iter()
            .map(|a| opt(&a.identity.as_ref().and_then(|i| i.email.clone())))
            .collect(),
    );
    push(
        "identity",
        "name",
        report
            .accounts
            .iter()
            .map(|a| opt(&a.identity.as_ref().and_then(|i| i.name.clone())))
            .collect(),
    );
    push(
        "identity",
        "userId",
        report
            .accounts
            .iter()
            .map(|a| opt(&a.identity.as_ref().map(|i| i.user_id.clone())))
            .collect(),
    );
    push(
        "identity",
        "plan",
        report
            .accounts
            .iter()
            .map(|a| opt(&a.identity.as_ref().and_then(|i| i.plan.clone())))
            .collect(),
    );

    push(
        "workspace",
        "workspaceId",
        report
            .accounts
            .iter()
            .map(|a| opt(&a.workspace.as_ref().map(|w| w.workspace_id.clone())))
            .collect(),
    );
    push(
        "workspace",
        "name",
        report
            .accounts
            .iter()
            .map(|a| opt(&a.workspace.as_ref().and_then(|w| w.name.clone())))
            .collect(),
    );
    push(
        "workspace",
        "role",
        report
            .accounts
            .iter()
            .map(|a| opt(&a.workspace.as_ref().and_then(|w| w.role.clone())))
            .collect(),
    );

    // One group per window kind, so 5h and 7d never land in the same line.
    for kind in ["5h", "7d"] {
        for (label, getter) in [
            (
                "使用",
                window_used as fn(&crate::model::WindowOut) -> String,
            ),
            (
                "上限",
                window_limit as fn(&crate::model::WindowOut) -> String,
            ),
            (
                "残",
                window_remaining as fn(&crate::model::WindowOut) -> String,
            ),
            (
                "残 %",
                window_percent as fn(&crate::model::WindowOut) -> String,
            ),
            (
                "reset まで秒",
                window_reset_secs as fn(&crate::model::WindowOut) -> String,
            ),
            (
                "reset 時刻",
                window_resets_at as fn(&crate::model::WindowOut) -> String,
            ),
        ] {
            let group: &'static str = match kind {
                "5h" => "window 5h",
                _ => "window 7d",
            };
            push(
                group,
                label,
                report
                    .accounts
                    .iter()
                    .map(|a| {
                        a.quota
                            .as_ref()
                            .and_then(|q| q.windows.iter().find(|w| w.kind == kind))
                            .map(getter)
                            .unwrap_or_default()
                    })
                    .collect(),
            );
        }
    }

    push(
        "quota",
        "利用可能クレジット",
        report
            .accounts
            .iter()
            .map(|a| {
                a.quota
                    .as_ref()
                    .and_then(|q| q.credits.as_ref())
                    .and_then(|c| c.total_available_credits.clone())
                    .unwrap_or_default()
            })
            .collect(),
    );
    push(
        "quota",
        "wallet $",
        report
            .accounts
            .iter()
            .map(|a| {
                a.quota
                    .as_ref()
                    .and_then(|q| q.wallet.as_ref())
                    .and_then(|w| w.balance_usd.clone())
                    .unwrap_or_default()
            })
            .collect(),
    );
    push(
        "quota",
        "課金モード",
        report
            .accounts
            .iter()
            .map(|a| {
                a.quota
                    .as_ref()
                    .and_then(|q| q.billing.as_ref())
                    .and_then(|b| b.billing_mode.clone())
                    .unwrap_or_default()
            })
            .collect(),
    );
    push(
        "quota",
        "プラン区分",
        report
            .accounts
            .iter()
            .map(|a| {
                a.quota
                    .as_ref()
                    .and_then(|q| q.plan.as_ref())
                    .and_then(|p| p.tier.clone())
                    .unwrap_or_default()
            })
            .collect(),
    );

    push(
        "consumption",
        "リクエスト回数",
        report
            .accounts
            .iter()
            .map(|a| {
                a.quota
                    .as_ref()
                    .and_then(|q| q.consumption.as_ref())
                    .and_then(|c| c.usage_count)
                    .map(|n| n.to_string())
                    .unwrap_or_default()
            })
            .collect(),
    );
    push(
        "consumption",
        "累計消費 $",
        report
            .accounts
            .iter()
            .map(|a| {
                a.quota
                    .as_ref()
                    .and_then(|q| q.consumption.as_ref())
                    .and_then(|c| c.total_consumed_usd.clone())
                    .unwrap_or_default()
            })
            .collect(),
    );

    push(
        "features",
        "自動チャージ",
        report
            .accounts
            .iter()
            .map(|a| {
                a.quota
                    .as_ref()
                    .and_then(|q| q.auto_recharge.as_ref())
                    .map(|r| match r.enabled {
                        Some(true) => "有効",
                        Some(false) => "無効",
                        None => "",
                    })
                    .unwrap_or("")
                    .to_string()
            })
            .collect(),
    );
    push(
        "features",
        "付与モデル数",
        report
            .accounts
            .iter()
            .map(|a| {
                a.quota
                    .as_ref()
                    .and_then(|q| q.entitled_models.as_ref())
                    .map(|m| m.len().to_string())
                    .unwrap_or_default()
            })
            .collect(),
    );
    push(
        "features",
        "モデル可否",
        report
            .accounts
            .iter()
            .map(|a| {
                a.quota
                    .as_ref()
                    .and_then(|q| q.preflight.as_ref())
                    .and_then(|p| p.eligible)
                    .map(bool_text)
                    .unwrap_or_default()
            })
            .collect(),
    );

    push(
        "diagnostics",
        "エラー件数",
        report
            .accounts
            .iter()
            .map(|a| a.errors.len().to_string())
            .collect(),
    );
    push(
        "diagnostics",
        "保存元",
        report
            .accounts
            .iter()
            .map(|a| a.store.clone().unwrap_or_default())
            .collect(),
    );

    Comparison {
        columns,
        notes,
        rows,
    }
}

impl Comparison {
    /// The serializable form the web API returns.
    pub fn to_out(&self) -> crate::model::ComparisonOut {
        crate::model::ComparisonOut {
            columns: self.columns.clone(),
            notes: self.notes.clone(),
            rows: self
                .rows
                .iter()
                .map(|r| crate::model::ComparisonRowOut {
                    group: r.group.to_string(),
                    label: r.label.clone(),
                    values: r.values.clone(),
                })
                .collect(),
        }
    }
}

fn bool_text(v: bool) -> String {
    if v {
        "はい".to_string()
    } else {
        "いいえ".to_string()
    }
}

fn opt(v: &Option<String>) -> String {
    v.clone().unwrap_or_default()
}

fn window_used(w: &crate::model::WindowOut) -> String {
    w.used_credits.clone().unwrap_or_default()
}

fn window_limit(w: &crate::model::WindowOut) -> String {
    w.limit_credits.clone().unwrap_or_default()
}

fn window_remaining(w: &crate::model::WindowOut) -> String {
    w.remaining_credits.clone().unwrap_or_default()
}

fn window_percent(w: &crate::model::WindowOut) -> String {
    w.remaining_percent
        .map(|p| format!("{p:.2}%"))
        .unwrap_or_default()
}

fn window_reset_secs(w: &crate::model::WindowOut) -> String {
    w.resets_in_seconds
        .map(|s| s.to_string())
        .unwrap_or_default()
}

fn window_resets_at(w: &crate::model::WindowOut) -> String {
    w.resets_at.clone().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_width_counts_wide_characters_as_two() {
        assert_eq!(display_width("abc"), 3);
        assert_eq!(display_width("項目"), 4);
        assert_eq!(display_width(""), 0);
    }
}
