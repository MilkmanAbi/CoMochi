//! Where a window read spends its time. Prints timings only.
//! Usage: uia_timing <path to comochi-testapp.exe>

#[cfg(not(windows))]
fn main() {}

#[cfg(windows)]
fn main() {
    timing::run().expect("timing");
}

#[cfg(windows)]
// A measurement tool: the fixture also closes itself after a few minutes.
#[allow(clippy::zombie_processes)]
mod timing {
    use comochi_win::uia::Walker;
    use comochi_win::win;
    use std::time::{Duration, Instant};
    use windows::core::PCWSTR;
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
    use windows::Win32::UI::Accessibility::*;
    use windows::Win32::UI::WindowsAndMessaging::FindWindowExW;

    fn median(mut f: impl FnMut()) -> f64 {
        let mut times: Vec<f64> = (0..7)
            .map(|_| {
                let start = Instant::now();
                f();
                start.elapsed().as_secs_f64() * 1000.0
            })
            .collect();
        times.sort_by(f64::total_cmp);
        times[3]
    }

    pub fn run() -> comochi_win::Result<()> {
        comochi_win::init()?;
        let fixture = std::env::args().nth(1).expect("fixture path");
        let title = format!("uia-timing {}", std::process::id());
        let mut child = std::process::Command::new(&fixture)
            .arg(std::env::temp_dir().join("uia-timing.log"))
            .arg(&title)
            .spawn()
            .expect("spawn");
        std::thread::sleep(Duration::from_millis(700));
        let window = win::list()
            .into_iter()
            .find(|w| w.title == title)
            .map(|w| win::handle(w.id))
            .expect("window");

        let walker = Walker::new()?;
        println!(
            "full snapshot      {:7.1} ms",
            median(|| drop(walker.snapshot(window)))
        );
        println!(
            "popups_of          {:7.1} ms",
            median(|| drop(win::popups_of(window)))
        );
        unsafe {
            let automation: IUIAutomation =
                CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)?;
            println!(
                "ElementFromHandle  {:7.1} ms",
                median(|| drop(automation.ElementFromHandle(window)))
            );
            let groups: &[(&str, &[UIA_PROPERTY_ID])] = &[
                ("control type only", &[UIA_ControlTypePropertyId]),
                (
                    "+ name, ids, rect",
                    &[
                        UIA_NamePropertyId,
                        UIA_AutomationIdPropertyId,
                        UIA_BoundingRectanglePropertyId,
                        UIA_NativeWindowHandlePropertyId,
                    ],
                ),
                ("+ runtime id", &[UIA_RuntimeIdPropertyId]),
                (
                    "+ state flags",
                    &[
                        UIA_IsEnabledPropertyId,
                        UIA_IsOffscreenPropertyId,
                        UIA_HasKeyboardFocusPropertyId,
                        UIA_IsPasswordPropertyId,
                    ],
                ),
                (
                    "+ pattern availability",
                    &[
                        UIA_IsInvokePatternAvailablePropertyId,
                        UIA_IsTogglePatternAvailablePropertyId,
                        UIA_IsSelectionItemPatternAvailablePropertyId,
                        UIA_IsExpandCollapsePatternAvailablePropertyId,
                        UIA_IsValuePatternAvailablePropertyId,
                        UIA_IsScrollPatternAvailablePropertyId,
                        UIA_IsRangeValuePatternAvailablePropertyId,
                    ],
                ),
                (
                    "+ pattern values",
                    &[
                        UIA_ValueValuePropertyId,
                        UIA_ValueIsReadOnlyPropertyId,
                        UIA_RangeValueValuePropertyId,
                        UIA_ToggleToggleStatePropertyId,
                        UIA_SelectionItemIsSelectedPropertyId,
                        UIA_ExpandCollapseExpandCollapseStatePropertyId,
                    ],
                ),
                ("+ is modal", &[UIA_WindowIsModalPropertyId]),
            ];
            let mut included: Vec<UIA_PROPERTY_ID> = Vec::new();
            for (name, more) in groups {
                included.extend_from_slice(more);
                for (view, raw) in [("control view", false)] {
                    let cache = automation.CreateCacheRequest()?;
                    for &p in &included {
                        cache.AddProperty(p)?;
                    }
                    cache.SetTreeScope(TreeScope_Subtree)?;
                    if !raw {
                        cache.SetTreeFilter(&automation.ControlViewCondition()?)?;
                    }
                    let element = automation.ElementFromHandle(window)?;
                    println!(
                        "{name:<24} {:7.1} ms ({view})",
                        median(|| drop(element.BuildUpdatedCache(&cache)))
                    );
                }
            }

            for (label, scope, filtered) in [
                ("subtree raw view", TreeScope_Subtree, false),
                (
                    "children, control view",
                    windows::Win32::UI::Accessibility::TreeScope(
                        TreeScope_Element.0 | TreeScope_Children.0,
                    ),
                    true,
                ),
                ("element only", TreeScope_Element, true),
            ] {
                let cache = automation.CreateCacheRequest()?;
                cache.AddProperty(UIA_ControlTypePropertyId)?;
                cache.SetTreeScope(scope)?;
                if filtered {
                    cache.SetTreeFilter(&automation.ControlViewCondition()?)?;
                } else {
                    cache.SetTreeFilter(&automation.RawViewCondition()?)?;
                }
                let element = automation.ElementFromHandle(window)?;
                println!(
                    "{label:<24} {:7.1} ms",
                    median(|| drop(element.BuildUpdatedCache(&cache)))
                );
            }
            println!("-- each child window as its own subtree");
            let cache = automation.CreateCacheRequest()?;
            cache.AddProperty(UIA_ControlTypePropertyId)?;
            cache.SetTreeScope(TreeScope_Subtree)?;
            cache.SetTreeFilter(&automation.ControlViewCondition()?)?;
            let mut next = FindWindowExW(Some(window), None, PCWSTR::null(), PCWSTR::null()).ok();
            while let Some(child_window) = next {
                let element = automation.ElementFromHandle(child_window)?;
                println!(
                    "{:<24} {:7.1} ms",
                    win::class_name(child_window),
                    median(|| drop(element.BuildUpdatedCache(&cache)))
                );
                next = FindWindowExW(
                    Some(window),
                    Some(child_window),
                    PCWSTR::null(),
                    PCWSTR::null(),
                )
                .ok();
            }
        }
        let _ = child.kill();
        let _ = child.wait();
        Ok(())
    }
}
