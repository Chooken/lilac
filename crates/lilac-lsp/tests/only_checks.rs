//! A check that keeps no code (`Config::only_checks`) finds what one that keeps all of it finds, with the
//! same calls on the way.

use std::path::{Path, PathBuf};

use lilac_driver::{Keep, Session, Target};
use lilac_lsp::fs::OverlayFs;
use lilac_span::hash::HashMap;

/// The problems of the program at `path`, as they are shown.
fn problems(path: &Path, only_checks: bool) -> String {
    let repository = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let standard = repository.join("lib/Standard");
    let mut session = Session::new();
    session.config.libraries = vec![("Standard".to_owned(), standard)];
    session.config.target = Target::host();
    session.config.has_chosen_target = true;
    session.config.keep_analysis = Keep::Partial;
    session.config.check_arms = true;
    session.config.only_checks = only_checks;
    let source = std::fs::read_to_string(path).expect("it is there");
    let empty = HashMap::default();
    let mut fs = OverlayFs { overlay: &empty };
    let name = path.to_string_lossy();
    let module = session.compile_file_with_stages(&name, &source, &mut fs, &mut |_, _| {});
    if let Ok(module) = module {
        let insts = module.funcs.iter().flat_map(|func| &func.blocks);
        let count: usize = insts.map(|block| block.insts.len()).sum();
        assert_eq!(count < module.funcs.len() * 5, only_checks, "{count}");
    }
    session.render_diagnostics()
}

#[test]
fn a_check_without_the_code_finds_the_same() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/run");
    let mut programs: Vec<PathBuf> = std::fs::read_dir(&folder)
        .expect("tests/run")
        .filter_map(|entry| Some(entry.ok()?.path()))
        .collect();
    programs.sort();
    // What is found once there is code to look at.
    let is_late = |text: &str| {
        ["E031", "E037", "E078", "E085"]
            .iter()
            .any(|code| text.contains(code))
    };
    let mut late = 0;
    for path in programs {
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        if !is_late(&text) || text.contains("// no-standard") {
            continue;
        }
        let whole = problems(&path, false);
        assert_eq!(problems(&path, true), whole, "{}", path.display());
        late += usize::from(whole.contains("error[E031]") || whole.contains("error[E078]"));
    }
    assert!(
        late > 10,
        "{late} programs have what the code is needed for"
    );

    let fine = problems(&folder.join("array_out_of_bounds.lilac"), true);
    assert_eq!(fine, "");
}
