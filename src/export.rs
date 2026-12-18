use crate::model::{Invoice, MemoGroup, ReportRow};
use chrono::Local;
use std::error::Error;
use std::path::Path;

pub fn export_report_csv(
    path: &Path,
    rows: &[ReportRow],
    currency_symbol: &str,
) -> Result<(), Box<dyn Error>> {
    let mut wtr = csv::Writer::from_path(path)?;
    wtr.write_record([
        "Date",
        "Client",
        "Project",
        "Memo",
        "Start",
        "End",
        "Raw_Seconds",
        "Raw_Hours",
        "Rounded_Hours",
        "Billable",
        "Hourly_Rate",
        "Currency",
        "Amount",
    ])?;

    for r in rows {
        let start_local = r.started_at.with_timezone(&Local);
        let end_local = r.ended_at.with_timezone(&Local);
        // Ends on a later calendar day than it started (worked past midnight)
        let later_days = (end_local.date_naive() - start_local.date_naive()).num_days();
        wtr.write_record([
            r.day.format("%Y-%m-%d").to_string(),
            r.client.clone(),
            r.card_title.clone(),
            r.description.clone(),
            start_local.format("%H:%M").to_string(),
            if r.is_running {
                "Active".to_string()
            } else if later_days > 0 {
                format!("{} (+{later_days}d)", end_local.format("%H:%M"))
            } else {
                end_local.format("%H:%M").to_string()
            },
            r.raw_secs.to_string(),
            format!("{:.2}", r.raw_secs as f64 / 3600.0),
            format!("{:.2}", r.rounded_secs as f64 / 3600.0),
            if r.billable { "Yes" } else { "No" }.to_string(),
            format!("{:.2}", r.hourly_rate),
            currency_symbol.to_string(),
            format!("{:.2}", r.amount),
        ])?;
    }

    wtr.flush()?;
    Ok(())
}

/// Invoice-ready CSV: one line per client, box and memo, with how often and how long.
pub fn export_memo_summary_csv(
    path: &Path,
    groups: &[MemoGroup],
    currency_symbol: &str,
) -> Result<(), Box<dyn Error>> {
    let mut wtr = csv::Writer::from_path(path)?;
    wtr.write_record([
        "Client",
        "Project",
        "Memo",
        "Times",
        "First_Date",
        "Last_Date",
        "Raw_Hours",
        "Rounded_Hours",
        "Billable",
        "Hourly_Rate",
        "Currency",
        "Amount",
    ])?;
    for g in groups {
        wtr.write_record([
            g.client.clone(),
            g.card_title.clone(),
            g.memo.clone(),
            g.count.to_string(),
            g.first.format("%Y-%m-%d").to_string(),
            g.last.format("%Y-%m-%d").to_string(),
            format!("{:.2}", g.raw_secs as f64 / 3600.0),
            format!("{:.2}", g.rounded_secs as f64 / 3600.0),
            if g.billable { "Yes" } else { "No" }.to_string(),
            format!("{:.2}", g.hourly_rate),
            currency_symbol.to_string(),
            format!("{:.2}", g.amount),
        ])?;
    }
    wtr.flush()?;
    Ok(())
}

/// An invoice's rows as a spreadsheet: one line per row, then the total.
pub fn export_invoice_csv(path: &Path, inv: &Invoice) -> Result<(), Box<dyn Error>> {
    let mut wtr = csv::Writer::from_path(path)?;
    wtr.write_record(["Date", "Ticket", "Description", "Hours", "Hourly_Rate", "Currency", "Amount"])?;
    for line in &inv.lines {
        wtr.write_record([
            line.date.map(|d| d.format("%Y-%m-%d").to_string()).unwrap_or_default(),
            line.ticket.clone(),
            line.description.clone(),
            format!("{:.2}", line.hours),
            format!("{:.2}", inv.hourly_rate),
            inv.currency.clone(),
            format!("{:.2}", line.hours * inv.hourly_rate),
        ])?;
    }
    wtr.write_record([
        String::new(),
        String::new(),
        format!("Total ({})", inv.number),
        format!("{:.2}", inv.total_hours()),
        format!("{:.2}", inv.hourly_rate),
        inv.currency.clone(),
        format!("{:.2}", inv.total_amount()),
    ])?;
    wtr.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;
    use tempfile::tempdir;

    #[test]
    fn csv_export_escapes_commas_and_quotes() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("report.csv");
        let now = Utc::now();
        let rows = vec![ReportRow {
            session_id: Some("s1".into()),
            card_id: "c1".into(),
            card_title: "Greenway, Inc.".into(),
            client: "Greenway".into(),
            color_hex: "#14b8a6".into(),
            billable: true,
            hourly_rate: 85.0,
            description: "Fixed \"quote\", comma, and API".into(),
            started_at: now,
            ended_at: now,
            day: now.date_naive(),
            raw_secs: 1800,
            rounded_secs: 1800,
            amount: 42.5,
            is_live: false,
            is_running: false,
            manual: false,
            remote_device: None,
        }];

        export_report_csv(&file, &rows, "$").unwrap();
        let content = std::fs::read_to_string(&file).unwrap();
        assert!(content.contains("\"Greenway, Inc.\""));
        assert!(content.contains("\"Fixed \"\"quote\"\", comma, and API\""));
        assert!(content.contains("42.50"));
    }
}
