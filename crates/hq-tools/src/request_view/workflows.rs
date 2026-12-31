//! A workflow push: where it goes, then every changed line of each workflow file.

use super::*;

pub(super) fn view(args: &Value) -> View {
    let row = |label: &str, value: &Value| Row {
        label: label.to_string(),
        value: whole(value),
    };
    let mut rows = vec![
        row("Repository", &args["repository"]),
        row("Branch", &args["branch"]),
        row("Commit", &args["commit"]),
        row("Other files in this push", &args["other_files"]),
    ];
    for change in args["changes"].as_array().into_iter().flatten() {
        rows.push(Row {
            label: whole(&change["file"]),
            value: whole(&change["patch"]),
        });
    }
    View {
        does: "push a workflow change".to_string(),
        rows,
        notes: vec![
            "A workflow runs on GitHub with the repository's secrets as soon as it is pushed."
                .to_string(),
        ],
        ..View::default()
    }
}
