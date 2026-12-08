//! pygame_wallopino —— 桌面壁纸（Windows 专属顶层模块：`import pygame_wallopino`）。
//!
//! 把本进程窗口挂进 Windows 桌面层级（Progman / WorkerW），当成可交互的
//! 动态壁纸。底层是 wallopino 0.1，适配层在 `pygame_wallopino` crate。
//!
//! 平台：仅 Windows。非 Windows 目标上本模块不存在（`import` 直接
//! ImportError）——`rpy/mod.rs` 里的声明带 `target_os = "windows"` 门控。
//!
//! 会话模型（偏原始）：进程内同时只允许一个壁纸会话、一个转发会话，
//! `attach()` → `detach()`、`forward()` → `exit()`。`Wallpaper` / `Forwarder`
//! 对象只是令牌，真正的上游对象在 thread_local 里（`AttachWindow` 是
//! `!Send + !Sync`，只能留主线程）。
//!
//! ⚠️ attach 之后窗口被 reparent 成 `WS_CHILD` 并按显示器尺寸重排，
//! **不要再调改窗口尺寸的接口**（`set_mode` 等）；要改先 `detach()`。

#![allow(unused_imports)]
use rustpython_derive::{pymodule, pyclass, FromArgs};
use rustpython_vm::{PyPayload, PyRef, PyResult, VirtualMachine};
use std::cell::RefCell;

use crate::rpy::pygame::pygame::PyScreen;
use ::pygame_wallopino as wpi;

#[pymodule(name = "pygame_wallopino")]
pub mod pygame_wallopino {
    use rustpython_derive::{pyclass, FromArgs};
    use rustpython_vm::{PyObjectRef, PyPayload, PyRef, PyResult, VirtualMachine};
    use std::cell::RefCell;

    use crate::rpy::pygame::pygame::PyScreen;
    use ::pygame_wallopino as wpi;

    thread_local! {
        /// 当前壁纸会话（`!Send`，钉在主线程）。
        static SESSION: RefCell<Option<wpi::Wallpaper>> = const { RefCell::new(None) };
        /// 当前输入转发会话。
        static FORWARDER: RefCell<Option<wpi::Forwarding>> = const { RefCell::new(None) };
    }

    /// 从 Python 侧的 Screen 对象解出原生窗口句柄。
    ///
    /// `screen=None` → 主窗（`"main"`）；否则按 `Screen.id` 去窗口注册表里找。
    /// 这是"句柄转换层"的输入方向：Python 只递对象，不碰整数。
    fn resolve_hwnd(screen: Option<&PyRef<PyScreen>>, vm: &VirtualMachine) -> PyResult<isize> {
        let id = screen.map(|s| s.id.as_str()).unwrap_or("main");
        let h = starfish_pygame::display::with_windows(|list| {
            list.iter()
                .find(|(n, _)| n.as_str() == id)
                .map(|(_, w)| w.hwnd())
        })
        .flatten()
        .unwrap_or(0);
        if h == 0 {
            return Err(vm.new_runtime_error(format!(
                "窗口 '{id}' 没有可用的 HWND——先 pygame.display.set_mode() 建窗"
            )));
        }
        Ok(h)
    }

    // ── Monitor ──────────────────────────────────────────────────────

    /// 显示器矩形（虚拟桌面坐标，左上角归一到 0,0）。
    #[pyattr]
    #[pyclass(module = "pygame_wallopino", name = "Monitor", unhashable = true)]
    #[derive(Debug, Clone, PyPayload)]
    pub(crate) struct PyMonitor {
        inner: wpi::Monitor,
    }

    #[pyclass]
    impl PyMonitor {
        /// 显示器左上角 X（虚拟桌面坐标）。
        #[pygetset]
        fn x(&self) -> i32 {
            self.inner.x
        }

        /// 显示器左上角 Y。
        #[pygetset]
        fn y(&self) -> i32 {
            self.inner.y
        }

        /// 显示器宽度（物理像素）。
        #[pygetset]
        fn width(&self) -> i32 {
            self.inner.width
        }

        /// 显示器高度。
        #[pygetset]
        fn height(&self) -> i32 {
            self.inner.height
        }

        /// 可用区左上角 X（扣掉任务栏）。
        #[pygetset]
        fn work_x(&self) -> i32 {
            self.inner.work_x
        }

        /// 可用区左上角 Y。
        #[pygetset]
        fn work_y(&self) -> i32 {
            self.inner.work_y
        }

        /// 可用区宽度。
        #[pygetset]
        fn work_width(&self) -> i32 {
            self.inner.work_width
        }

        /// 可用区高度。
        #[pygetset]
        fn work_height(&self) -> i32 {
            self.inner.work_height
        }
    }

    fn wrap_monitors(list: Vec<wpi::Monitor>, vm: &VirtualMachine) -> Vec<PyObjectRef> {
        list.into_iter()
            .map(|m| PyMonitor { inner: m }.into_ref(&vm.ctx).into())
            .collect()
    }

    // ── Wallpaper ────────────────────────────────────────────────────

    /// 已贴到桌面的壁纸会话令牌。
    #[pyattr]
    #[pyclass(module = "pygame_wallopino", name = "Wallpaper", unhashable = true)]
    #[derive(Debug, PyPayload)]
    pub(crate) struct PyWallpaper {}

    #[pyclass]
    impl PyWallpaper {
        /// 进程内是否还有活着的壁纸会话。
        #[pymethod]
        fn is_attached(&self) -> bool {
            SESSION.with(|s| s.borrow().is_some())
        }

        /// 开启 z-order 看门狗：桌面层级被系统重组（切虚拟桌面 / 切换用户）
        /// 时自动把窗口重新挂回正确位置。`delay_ms` 是检查间隔。
        #[pymethod]
        fn start_watcher(&self, delay_ms: i64, vm: &VirtualMachine) -> PyResult<()> {
            let d = delay_ms.max(1) as u64;
            SESSION.with(|s| {
                s.borrow_mut()
                    .as_mut()
                    .ok_or_else(|| vm.new_runtime_error("没有活动的壁纸会话".to_string()))
                    .and_then(|w| w.start_watcher(d).map_err(|e| vm.new_runtime_error(e)))
            })
        }

        #[pymethod]
        fn stop_watcher(&self, vm: &VirtualMachine) -> PyResult<()> {
            SESSION.with(|s| {
                s.borrow_mut()
                    .as_mut()
                    .ok_or_else(|| vm.new_runtime_error("没有活动的壁纸会话".to_string()))
                    .and_then(|w| w.stop_watcher().map_err(|e| vm.new_runtime_error(e)))
            })
        }

        /// 恢复原壁纸并清空句柄。之后本对象不可再用。
        #[pymethod]
        fn detach(&self, vm: &VirtualMachine) -> PyResult<()> {
            let cur = SESSION.with(|s| s.borrow_mut().take());
            match cur {
                Some(mut w) => w.detach().map_err(|e| vm.new_runtime_error(e)),
                None => Err(vm.new_runtime_error("没有活动的壁纸会话".to_string())),
            }
        }

        /// 轮询五个鼠标键状态（每帧调）。贴桌面后窗口收不到普通鼠标消息，
        /// 交互要么靠这个轮询，要么用 `forward()` 转发。
        #[pymethod]
        fn update_mouse_state(&self, vm: &VirtualMachine) -> PyResult<()> {
            SESSION.with(|s| {
                s.borrow_mut()
                    .as_mut()
                    .ok_or_else(|| vm.new_runtime_error("没有活动的壁纸会话".to_string()))
                    .and_then(|w| w.update_mouse_state().map_err(|e| vm.new_runtime_error(e)))
            })
        }

        /// 光标位置，相对**所选显示器**左上角（物理像素）。
        #[pymethod]
        fn mouse_pos(&self) -> (f32, f32) {
            SESSION.with(|s| s.borrow().as_ref().map(|w| w.mouse_pos()).unwrap_or((0.0, 0.0)))
        }

        /// 该键本帧是否刚按下（边沿）。0 左 / 1 右 / 2 中 / 3 X1 / 4 X2。
        #[pymethod]
        fn mouse_pressed(&self, button: i32) -> bool {
            SESSION.with(|s| s.borrow().as_ref().map(|w| w.mouse_pressed(button)).unwrap_or(false))
        }

        /// 该键当前是否按住。
        #[pymethod]
        fn mouse_down(&self, button: i32) -> bool {
            SESSION.with(|s| s.borrow().as_ref().map(|w| w.mouse_down(button)).unwrap_or(false))
        }

        /// 该键本帧是否刚松开（边沿）。
        #[pymethod]
        fn mouse_released(&self, button: i32) -> bool {
            SESSION.with(|s| s.borrow().as_ref().map(|w| w.mouse_released(button)).unwrap_or(false))
        }

        /// 该键当前是否处于松开状态。
        #[pymethod]
        fn mouse_up(&self, button: i32) -> bool {
            SESSION.with(|s| s.borrow().as_ref().map(|w| w.mouse_up(button)).unwrap_or(false))
        }

        /// 已选中的显示器；无会话时为 None。
        #[pymethod]
        fn monitor(&self, vm: &VirtualMachine) -> Option<PyRef<PyMonitor>> {
            SESSION.with(|s| {
                s.borrow()
                    .as_ref()
                    .and_then(|w| w.monitor())
                    .map(|m| PyMonitor { inner: m }.into_ref(&vm.ctx))
            })
        }

        /// 是否为 24H2 之前的旧桌面层级。
        #[pymethod]
        fn is_pre_24h2(&self) -> bool {
            SESSION.with(|s| s.borrow().as_ref().map(|w| w.is_pre_24h2()).unwrap_or(false))
        }

        /// 句柄快照（诊断用）：`(progman, workerw, shell_view, engine)`，0 = 未探测到。
        #[pymethod]
        fn handles(&self) -> (isize, isize, isize, isize) {
            SESSION.with(|s| {
                s.borrow()
                    .as_ref()
                    .map(|w| {
                        let h = w.handles();
                        (h.progman, h.workerw, h.shell_view, h.engine)
                    })
                    .unwrap_or((0, 0, 0, 0))
            })
        }

        /// 当前会话可见的显示器列表。
        #[pymethod]
        fn enumerate_monitors(&self, vm: &VirtualMachine) -> PyResult<Vec<PyObjectRef>> {
            SESSION.with(|s| {
                s.borrow_mut()
                    .as_mut()
                    .ok_or_else(|| vm.new_runtime_error("没有活动的壁纸会话".to_string()))
                    .and_then(|w| {
                        w.enumerate_monitors()
                            .map(|l| wrap_monitors(l, vm))
                            .map_err(|e| vm.new_runtime_error(e))
                    })
            })
        }
    }

    // ── Forwarder ────────────────────────────────────────────────────

    /// 全局输入转发会话令牌。
    #[pyattr]
    #[pyclass(module = "pygame_wallopino", name = "Forwarder", unhashable = true)]
    #[derive(Debug, PyPayload)]
    pub(crate) struct PyForwarder {}

    #[pyclass]
    impl PyForwarder {
        /// 暂停转发（钩子仍装着，事件丢弃）。
        #[pymethod]
        fn pause(&self, vm: &VirtualMachine) -> PyResult<()> {
            FORWARDER.with(|s| {
                s.borrow()
                    .as_ref()
                    .ok_or_else(|| vm.new_runtime_error("没有活动的转发会话".to_string()))
                    .and_then(|f| f.pause().map_err(|e| vm.new_runtime_error(e)))
            })
        }

        /// 恢复转发。
        #[pymethod]
        fn resume(&self, vm: &VirtualMachine) -> PyResult<()> {
            FORWARDER.with(|s| {
                s.borrow()
                    .as_ref()
                    .ok_or_else(|| vm.new_runtime_error("没有活动的转发会话".to_string()))
                    .and_then(|f| f.resume().map_err(|e| vm.new_runtime_error(e)))
            })
        }

        /// 当前是否在转发。
        #[pymethod]
        fn is_forwarding(&self) -> bool {
            FORWARDER.with(|s| s.borrow().as_ref().map(|f| f.is_forwarding()).unwrap_or(false))
        }

        /// 终止转发会话（卸载钩子 + 停线程）。
        #[pymethod]
        fn exit(&self, vm: &VirtualMachine) -> PyResult<()> {
            let cur = FORWARDER.with(|s| s.borrow_mut().take());
            match cur {
                Some(mut f) => f.exit().map_err(|e| vm.new_runtime_error(e)),
                None => Err(vm.new_runtime_error("没有活动的转发会话".to_string())),
            }
        }
    }

    // ── 顶层函数 ─────────────────────────────────────────────────────

    /// attach 收参
    #[derive(FromArgs)]
    struct AttachArgs {
        /// 目标窗口（`pygame.display.set_mode()` 的返回值）；省略 = 主窗
        #[pyarg(any, optional)]
        screen: Option<PyRef<PyScreen>>,
        /// 显示器序号；-1（默认）= 整块虚拟桌面
        #[pyarg(named, optional)]
        monitor: Option<i32>,
        /// 加 WS_EX_STATICEDGE 防止点击后脱离桌面层（tao 类框架需要）
        #[pyarg(named, optional)]
        static_edge: Option<bool>,
    }

    /// 把窗口贴到桌面当壁纸。
    ///
    /// ```python
    /// import pygame, pygame_wallopino as wp
    /// screen = pygame.display.set_mode((800, 600))
    /// w = wp.attach()              # 整块虚拟桌面
    /// w = wp.attach(monitor=0)     # 0 号显示器
    /// w.start_watcher(100)
    /// ...
    /// w.detach()
    /// ```
    #[pyfunction]
    fn attach(args: AttachArgs, vm: &VirtualMachine) -> PyResult<PyRef<PyWallpaper>> {
        if SESSION.with(|s| s.borrow().is_some()) {
            return Err(vm.new_runtime_error(
                "已有壁纸会话——先 detach() 再 attach()".to_string(),
            ));
        }
        let hwnd = resolve_hwnd(args.screen.as_ref(), vm)?;
        let w = wpi::Wallpaper::attach(
            hwnd,
            args.monitor,
            args.static_edge.unwrap_or(false),
        )
        .map_err(|e| vm.new_runtime_error(e))?;
        SESSION.with(|s| *s.borrow_mut() = Some(w));
        Ok(PyWallpaper {}.into_ref(&vm.ctx))
    }

    /// forward 收参
    #[derive(FromArgs)]
    struct ForwardArgs {
        /// 接收转发消息的窗口；省略 = 主窗
        #[pyarg(any, optional)]
        screen: Option<PyRef<PyScreen>>,
        /// 开鼠标捕获（默认 True）
        #[pyarg(named, optional)]
        mouse: Option<bool>,
        /// 开键盘捕获（默认 False）
        #[pyarg(named, optional)]
        keyboard: Option<bool>,
        /// 目标窗口不处理输入时，指定子窗口类名（如 "Chrome_WidgetWin_1"）
        #[pyarg(named, optional)]
        target_class: Option<String>,
    }

    /// 启动全局输入转发：捕获的键鼠事件被翻译成普通 Windows 消息投给窗口。
    #[pyfunction]
    fn forward(args: ForwardArgs, vm: &VirtualMachine) -> PyResult<PyRef<PyForwarder>> {
        if FORWARDER.with(|s| s.borrow().is_some()) {
            return Err(vm.new_runtime_error(
                "已有转发会话——先 exit() 再 forward()".to_string(),
            ));
        }
        let hwnd = resolve_hwnd(args.screen.as_ref(), vm)?;
        let f = wpi::forward(
            hwnd,
            args.target_class.as_deref(),
            args.mouse.unwrap_or(true),
            args.keyboard.unwrap_or(false),
        )
        .map_err(|e| vm.new_runtime_error(e))?;
        FORWARDER.with(|s| *s.borrow_mut() = Some(f));
        Ok(PyForwarder {}.into_ref(&vm.ctx))
    }

    /// hwnd_of 收参
    #[derive(FromArgs)]
    struct HwndArgs {
        #[pyarg(any, optional)]
        screen: Option<PyRef<PyScreen>>,
    }

    /// 从 Screen 解出原生 HWND（诊断用）。`screen=None` 取主窗。
    #[pyfunction]
    fn hwnd_of(args: HwndArgs, vm: &VirtualMachine) -> PyResult<isize> {
        resolve_hwnd(args.screen.as_ref(), vm)
    }

    /// 独立枚举显示器（不建立壁纸会话）。
    #[pyfunction]
    fn enumerate_monitors(vm: &VirtualMachine) -> PyResult<Vec<PyObjectRef>> {
        let list = wpi::enumerate_monitors().map_err(|e| vm.new_runtime_error(e))?;
        Ok(wrap_monitors(list, vm))
    }

    /// 系统是否支持动态壁纸（恒 True，能力探测用）。
    #[pyfunction]
    fn supports_dynamic_wallpaper() -> bool {
        wpi::supports_dynamic_wallpaper()
    }

    /// 系统是否支持多显示器壁纸。
    #[pyfunction]
    fn supports_multi_monitor() -> bool {
        wpi::supports_multi_monitor()
    }

    /// 显式清理：退出模块前调用（等价于各自的 detach/exit）。
    #[pyfunction]
    fn shutdown(vm: &VirtualMachine) -> PyResult<()> {
        let mut f = FORWARDER.with(|s| s.borrow_mut().take());
        if let Some(fw) = f.as_mut() {
            let _ = fw.exit();
        }
        let mut w = SESSION.with(|s| s.borrow_mut().take());
        if let Some(wp) = w.as_mut() {
            wp.detach().map_err(|e| vm.new_runtime_error(e))?;
        }
        Ok(())
    }
}

pub(crate) use self::pygame_wallopino::module_def;
