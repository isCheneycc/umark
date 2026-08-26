use gpui::{App, Menu, MenuItem, OsAction};
use umark_ui::shell::SafeTerminationAvailability;
use umark_ui::{
    actions::{
        CloseCurrentTab, CloseOtherTabs, CloseTabsToRight, MoveActiveDocumentToTrash,
        MoveWorkspaceEntry, MoveWorkspaceEntryToTrash, NewDocument, NewWorkspaceFolder,
        NewWorkspaceMarkdownFile, OpenAbout, OpenFile, OpenFolder, OpenSettings, QuitUmark,
        RefreshWorkspace, RenameWorkspaceEntry, RevealInFinder, RevealWorkspaceEntryInFinder,
        SaveDocument, SaveDocumentAs, ShowWelcome, ToggleFileSidebar, ToggleOutlineSidebar,
    },
    shell::{
        MenuCopy, MenuCut, MenuFind, MenuFindNext, MenuFindPrevious, MenuPaste, MenuRedo,
        MenuSelectAll, MenuUndo,
    },
};

#[cfg(debug_assertions)]
use umark_ui::actions::{
    RequestNativeTermination, ShowImeSpike, ShowLowLevelInputSpike, ShowPerformanceLab,
    ShowRichEditorDevelopment, ShowSourceEditorDevelopment,
};

pub fn run() {
    gpui_platform::application().run(|cx: &mut App| {
        gpui_component::init(cx);
        umark_ui::init(cx);

        let (termination_runtime, termination_diagnostic) = match crate::termination::install(cx) {
                Ok(runtime) => {
                    let report = runtime.installation_report();
                    eprintln!(
                        "Umark termination: installed on {} at 0x{:x}; selector={}, encoding={}, return_size={}, pointer_width={}, willTerminate_preserved={}",
                        report.delegate_class,
                        report.delegate_identity,
                        report.selector_installed,
                        report.method_encoding,
                        report.return_size,
                        report.pointer_width,
                        report.application_will_terminate_preserved,
                    );
                    (Some(runtime), None)
                }
                Err(error) => {
                    let message = format!(
                        "Editing is disabled because macOS safe-termination handling is unavailable. Bridge installation failed: {error}"
                    );
                    eprintln!("Umark termination: {message}");
                    (None, Some(message))
                }
            };

        let menus = vec![
            Menu::new("Umark").items([
                MenuItem::action("About Umark", OpenAbout),
                MenuItem::separator(),
                MenuItem::action("Settings…", OpenSettings),
                MenuItem::separator(),
                MenuItem::action("Quit Umark", QuitUmark),
            ]),
            Menu::new("File").items([
                MenuItem::action("New Document", NewDocument),
                MenuItem::action("New Markdown File in Workspace…", NewWorkspaceMarkdownFile),
                MenuItem::action("New Folder in Workspace…", NewWorkspaceFolder),
                MenuItem::separator(),
                MenuItem::action("Open File…", OpenFile),
                MenuItem::action("Open Folder…", OpenFolder),
                MenuItem::separator(),
                MenuItem::action("Save", SaveDocument),
                MenuItem::action("Save As…", SaveDocumentAs),
                MenuItem::separator(),
                MenuItem::action("Refresh Workspace", RefreshWorkspace),
                MenuItem::action("Reveal in Finder", RevealInFinder),
                MenuItem::action("Reveal Selected Workspace Entry", RevealWorkspaceEntryInFinder),
                MenuItem::separator(),
                MenuItem::action("Rename Selected Workspace Entry…", RenameWorkspaceEntry),
                MenuItem::action("Move Selected Workspace Entry…", MoveWorkspaceEntry),
                MenuItem::action("Move Selected Workspace Entry to Trash…", MoveWorkspaceEntryToTrash),
                MenuItem::action("Move Active Document to Trash…", MoveActiveDocumentToTrash),
                MenuItem::separator(),
                MenuItem::action("Close Tab", CloseCurrentTab),
                MenuItem::action("Close Other Tabs", CloseOtherTabs),
                MenuItem::action("Close Tabs to Right", CloseTabsToRight),
            ]),
            Menu::new("Edit").items([
                MenuItem::os_action("Undo", MenuUndo, OsAction::Undo),
                MenuItem::os_action("Redo", MenuRedo, OsAction::Redo),
                MenuItem::separator(),
                MenuItem::os_action("Cut", MenuCut, OsAction::Cut),
                MenuItem::os_action("Copy", MenuCopy, OsAction::Copy),
                MenuItem::os_action("Paste", MenuPaste, OsAction::Paste),
                MenuItem::os_action("Select All", MenuSelectAll, OsAction::SelectAll),
                MenuItem::separator(),
                MenuItem::action("Find", MenuFind),
                MenuItem::action("Find Next", MenuFindNext),
                MenuItem::action("Find Previous", MenuFindPrevious),
            ]),
            Menu::new("View").items([
                MenuItem::action("Toggle File Sidebar", ToggleFileSidebar),
                MenuItem::action("Toggle Outline", ToggleOutlineSidebar),
                MenuItem::separator(),
                MenuItem::action("Show Welcome", ShowWelcome),
            ]),
        ];

        #[cfg(debug_assertions)]
        let menus = {
            let mut menus = menus;
            menus.push(Menu::new("Developer").items([
                MenuItem::action("Source Editor Demo", ShowSourceEditorDevelopment),
                MenuItem::action("Rich Editor Demo", ShowRichEditorDevelopment),
                MenuItem::action("Performance Lab", ShowPerformanceLab),
                MenuItem::action("IME Spike", ShowImeSpike),
                MenuItem::action("Low-Level Input Spike", ShowLowLevelInputSpike),
                MenuItem::separator(),
                MenuItem::action("Request Native Termination", RequestNativeTermination),
            ]));
            menus
        };

        cx.set_menus(menus);

        cx.activate(true);

        let open_window = crate::window::open(cx);
        cx.spawn(async move |cx| {
            match open_window.await {
                Ok(opened) => {
                    cx.update(|cx| {
                        let diagnostic_root = opened.root.clone();
                        let window = opened.window;
                        let recovery_configured =
                            match umark_macos::application_recovery_directory() {
                                Ok(directory) => {
                                    let directory_display = directory.display().to_string();
                                    let root = diagnostic_root.clone();
                                    let configuration = root.update(cx, |root, cx| {
                                        root.configure_recovery_directory(directory, cx)
                                    });
                                    match configuration {
                                        Ok(()) => {
                                            eprintln!(
                                                "Umark Recovery: configured storage at {directory_display}"
                                            );
                                            true
                                        }
                                        Err(error) => {
                                            let message = format!(
                                                "Crash Recovery could not be configured: {error}"
                                            );
                                            eprintln!("Umark Recovery: {message}");
                                            diagnostic_root.update(cx, |root, cx| {
                                                root.report_application_diagnostic(message, cx);
                                            });
                                            false
                                        }
                                    }
                                }
                                Err(error) => {
                                    let message = format!(
                                        "Crash Recovery is unavailable because its Application Support path could not be resolved: {error}"
                                    );
                                    eprintln!("Umark Recovery: {message}");
                                    diagnostic_root.update(cx, |root, cx| {
                                        root.report_application_diagnostic(message, cx);
                                    });
                                    false
                                }
                            };
                        match umark_macos::application_temporary_attachments_directory() {
                            Ok(directory) => {
                                let directory_display = directory.display().to_string();
                                let configuration = diagnostic_root.update(cx, |root, cx| {
                                    root.configure_temporary_attachments_directory(directory, cx)
                                });
                                match configuration {
                                    Ok(()) => eprintln!(
                                        "Umark attachments: configured temporary storage at {directory_display}"
                                    ),
                                    Err(error) => {
                                        let message = format!(
                                            "Untitled image attachments could not be configured: {error}"
                                        );
                                        eprintln!("Umark attachments: {message}");
                                        diagnostic_root.update(cx, |root, cx| {
                                            root.report_application_diagnostic(message, cx);
                                        });
                                    }
                                }
                            }
                            Err(error) => {
                                let message = format!(
                                    "Untitled image attachments are unavailable because their Application Support path could not be resolved: {error}"
                                );
                                eprintln!("Umark attachments: {message}");
                                diagnostic_root.update(cx, |root, cx| {
                                    root.report_application_diagnostic(message, cx);
                                });
                            }
                        }
                        if let Some(message) = termination_diagnostic {
                            diagnostic_root.update(cx, |root, cx| {
                                root.disable_safe_termination_editing(message, cx);
                            });
                        }
                        let persistence = match crate::persistence::install(
                            opened,
                            recovery_configured,
                            cx,
                        ) {
                            Ok(runtime) => Some(runtime),
                            Err(error) => {
                                let message = format!(
                                    "Application-state persistence is unavailable: {error:#}. Umark will preserve document safety but cannot complete a normal guarded quit until state persistence is available."
                                );
                                eprintln!("Umark application state: {message}");
                                diagnostic_root.update(cx, |root, cx| {
                                    root.report_application_diagnostic(message, cx);
                                });
                                if recovery_configured {
                                    let root = diagnostic_root.clone();
                                    let recovery_start = window.update(cx, move |_, window, cx| {
                                        root.update(cx, |root, cx| {
                                            root.start_recovery_scan(window, cx)
                                        })
                                    });
                                    match recovery_start {
                                        Ok(Ok(())) => eprintln!(
                                            "Umark Recovery: startup scan scheduled without application-state persistence"
                                        ),
                                        Ok(Err(error)) => {
                                            let message = format!(
                                                "Crash Recovery could not be started: {error}"
                                            );
                                            eprintln!("Umark Recovery: {message}");
                                            diagnostic_root.update(cx, |root, cx| {
                                                root.report_application_diagnostic(message, cx);
                                            });
                                        }
                                        Err(error) => {
                                            let message = format!(
                                                "Crash Recovery could not reach the Umark window: {error}"
                                            );
                                            eprintln!("Umark Recovery: {message}");
                                            diagnostic_root.update(cx, |root, cx| {
                                                root.report_application_diagnostic(message, cx);
                                            });
                                        }
                                    }
                                }
                                None
                            }
                        };

                        if let Some(runtime) = termination_runtime {
                            let attachment = runtime.attach(
                                diagnostic_root.clone(),
                                window,
                                persistence,
                                cx,
                            );
                            match attachment {
                                Ok(())
                                    if runtime.safe_termination_availability()
                                        == SafeTerminationAvailability::Available =>
                                {
                                    if let Err(error) = diagnostic_root.update(cx, |root, cx| {
                                        root.enable_safe_termination_editing(cx)
                                    }) {
                                        let message = format!(
                                            "Editing is disabled because the verified macOS termination and Recovery prerequisites could not open the editing gate: {error}"
                                        );
                                        eprintln!("Umark termination: {message}");
                                        diagnostic_root.update(cx, |root, cx| {
                                            root.disable_safe_termination_editing(message, cx);
                                        });
                                    }
                                }
                                Ok(()) => {
                                    let message = String::from(
                                        "Editing is disabled because macOS safe-termination handling is unavailable. Installation evidence did not authorize editing.",
                                    );
                                    eprintln!("Umark termination: {message}");
                                    diagnostic_root.update(cx, |root, cx| {
                                        root.disable_safe_termination_editing(message, cx);
                                    });
                                }
                                Err(error) => {
                                    let message = format!(
                                        "Editing is disabled because macOS safe-termination handling is unavailable. The application coordinator could not attach: {error}"
                                    );
                                    eprintln!("Umark termination: {message}");
                                    diagnostic_root.update(cx, |root, cx| {
                                        root.disable_safe_termination_editing(message, cx);
                                    });
                                }
                            }
                        }
                    });
                }
                Err(error) => {
                    eprintln!("failed to open the Umark window: {error:#}");
                    match cx.update(|_| umark_macos::request_native_application_termination()) {
                        Ok(()) => {}
                        Err(termination_error) => eprintln!(
                            "failed to request native termination after window startup failed: {termination_error}"
                        ),
                    }
                }
            }
        })
        .detach();
    });
}
