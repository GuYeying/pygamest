//! pygame_wallopino —— 桌面壁纸适配层（Windows-only）。
//!
//! 定位：Python 绑定（`pygame-rs/src/rpy/pygame_wallopino`）的 Rust 侧底座。
//! 不做 pyclass、不做线程池、不藏会话——只把 wallopino 的三个类型包成
//! "能长期持有 + 能取句柄 + 错误是一条可读字符串"的形态。
//!
//! 上游 wallopino 0.1.1 有两处不便直接外露，本层就地抹平：
//!
//! 1. `wallopino::platform` 是私有模块 → `MonitorInfo` / `Vector2Platform`
//!    类型不可名（能拿到值、访问字段，但写不进函数签名）。这里换成
//!    [`Monitor`] 与 `(f32, f32)` 两个可名形态。
//! 2. 错误类型混用 `windows::core::Error` 与 `Box<dyn Error>`，这里统一成
//!    [`String`]——Python 侧只需要一条能打印的消息。
//!
//! 句柄约定：进出全是 `isize`，不要求调用方认识 `windows` crate 的 `HWND`。
//!
//! 非 Windows 目标：本 crate 是空壳（上游 `wallopino` 在非 Windows 上也是
//! 空库），调用方用 `cfg(target_os = "windows")` 门控即可。

#[cfg(windows)]
mod imp {
    use std::time::Duration;

    /// 显示器矩形（`wallopino::MonitorInfo` 的可名替身）。
    ///
    /// 坐标为**虚拟桌面坐标**（左上角最左的显示器归一化到 `(0, 0)`）；
    /// work 系列是扣掉任务栏 / 系统托盘后的可用区。
    #[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
    pub struct Monitor {
        pub x: i32,
        pub y: i32,
        pub width: i32,
        pub height: i32,
        pub work_x: i32,
        pub work_y: i32,
        pub work_width: i32,
        pub work_height: i32,
    }

    /// 桌面窗口句柄快照，`0` = 未探测到。
    ///
    /// 顺序对应 Windows 桌面层级：`progman`（顶层）→ `shell_view`（图标视图）
    /// → `workerw`（图标层背后的静态壁纸容器）；`engine` 是我们贴上去的那个。
    #[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
    pub struct Handles {
        pub progman: isize,
        pub workerw: isize,
        pub shell_view: isize,
        pub engine: isize,
    }

    /// 已贴到桌面的壁纸会话。
    ///
    /// `wallopino::AttachWindow` 是 `!Send + !Sync`（内部持 HWND 与桌面枚举
    /// 状态），只能留在创建它的线程——Python 绑定层存 thread_local。
    ///
    /// `inner` 为 `Option`：`detach()` 之后置空，所有方法据此报错而不是访问
    /// 已清理的句柄。
    pub struct Wallpaper {
        inner: Option<wallopino::AttachWindow>,
    }

    impl Wallpaper {
        /// 贴到桌面。
        ///
        /// - `hwnd`：要当作壁纸的窗口句柄（`isize`）
        /// - `monitor_index`：`Some(i)` 指定第 i 个显示器；`None` 或 `Some(-1)`
        ///   覆盖整块虚拟桌面
        /// - `static_edge_mode`：某些框架（tao 等）的窗口在收到点击后会脱离
        ///   桌面层，开启后加 `WS_EX_STATICEDGE` 防止；代价是带一圈边框
        ///   （wallopino 内部会反向缩放补偿）
        ///
        /// 注意：本调用会把窗口 reparent 成 `WS_CHILD` 并按显示器尺寸
        /// `SetWindowPos`——**之后不要再调 `set_mode` 之类改窗口尺寸的接口**。
        pub fn attach(
            hwnd: isize,
            monitor_index: Option<i32>,
            static_edge_mode: bool,
        ) -> Result<Self, String> {
            let mut inner = wallopino::AttachWindow::initialize().map_err(|e| e.to_string())?;
            let monitor = inner
                .get_wallpaper_target(monitor_index)
                .map_err(|e| e.to_string())?;
            inner
                .configure_wallpaper_window(hwnd, &monitor, static_edge_mode)
                .map_err(|e| e.to_string())?;
            Ok(Self { inner: Some(inner) })
        }

        /// 便捷入口：整块虚拟桌面 + 直接挂（= `attach(hwnd, None, mode)`）。
        pub fn auto_attach(hwnd: isize, static_edge_mode: bool) -> Result<Self, String> {
            wallopino::AttachWindow::auto_attach(hwnd, static_edge_mode)
                .map(|inner| Self { inner: Some(inner) })
                .map_err(|e| e.to_string())
        }

        fn get_mut(&mut self) -> Result<&mut wallopino::AttachWindow, String> {
            self.inner
                .as_mut()
                .ok_or_else(|| "wallpaper 已 detach".to_string())
        }

        /// 是否已 detach（Python 侧用来避免反复报错）。
        pub fn is_attached(&self) -> bool {
            self.inner.is_some()
        }

        /// 当前桌面层级句柄快照。
        pub fn handles(&self) -> Handles {
            match &self.inner {
                Some(w) => Handles {
                    progman: w
                        .progman_window_handle
                        .map(|h| h.0 as isize)
                        .unwrap_or(0),
                    workerw: w
                        .workerw_window_handle
                        .map(|h| h.0 as isize)
                        .unwrap_or(0),
                    shell_view: w
                        .shell_view_window_handle
                        .map(|h| h.0 as isize)
                        .unwrap_or(0),
                    engine: w
                        .engine_window_handle
                        .map(|h| h.0 as isize)
                        .unwrap_or(0),
                },
                None => Handles::default(),
            }
        }

        /// 已选中的显示器；未 attach 时为 `None`。
        pub fn monitor(&self) -> Option<Monitor> {
            self.inner.as_ref().and_then(|w| {
                w.selected_monitor.as_ref().map(|m| Monitor {
                    x: m.x,
                    y: m.y,
                    width: m.width,
                    height: m.height,
                    work_x: m.work_x,
                    work_y: m.work_y,
                    work_width: m.work_width,
                    work_height: m.work_height,
                })
            })
        }

        /// 是否为 24H2 之前的旧桌面层级（影响 z-order 修补路径）。
        pub fn is_pre_24h2(&self) -> bool {
            self.inner.as_ref().map(|w| w.is_pre_24h2).unwrap_or(false)
        }

        /// 开启 z-order 看门狗：桌面层级被系统重组（切虚拟桌面 / 切换用户）
        /// 时自动把窗口重新挂回正确位置。
        pub fn start_watcher(&mut self, delay_ms: u64) -> Result<(), String> {
            let d = Duration::from_millis(delay_ms.max(1));
            self.get_mut()?
                .start_watcher(d)
                .map_err(|s| s.to_string())
        }

        pub fn stop_watcher(&mut self) -> Result<(), String> {
            self.get_mut()?.stop_watcher().map_err(|e| e.to_string())
        }

        /// 恢复原壁纸并清空句柄。成功后本对象不可再用。
        ///
        /// 进程正常退出时 `Drop` 也会兜底，但异常退出路径不保证跑到——
        /// 需要"一定恢复"就显式调。
        pub fn detach(&mut self) -> Result<(), String> {
            let mut w = self
                .inner
                .take()
                .ok_or_else(|| "wallpaper 已 detach".to_string())?;
            w.cleanup().map_err(|e| e.to_string())
        }

        /// 轮询一次五个鼠标键的状态（每帧调一次）。
        ///
        /// 贴到桌面后窗口收不到普通 `WM_MOUSEMOVE` / 按键消息（被图标层挡住），
        /// 交互要么靠这个轮询，要么用 [`forward`] 把全局输入转发进来。
        pub fn update_mouse_state(&mut self) -> Result<(), String> {
            self.get_mut()?.update_mouse_state();
            Ok(())
        }

        /// 光标位置，相对**所选显示器**左上角（物理像素）。
        pub fn mouse_pos(&self) -> (f32, f32) {
            match &self.inner {
                Some(w) => {
                    let p = w.get_mouse_position();
                    (p.x, p.y)
                }
                None => (0.0, 0.0),
            }
        }

        /// 该键本帧是否刚按下（边沿）。0 左 / 1 右 / 2 中 / 3 X1 / 4 X2。
        pub fn mouse_pressed(&self, button: i32) -> bool {
            self.inner
                .as_ref()
                .map(|w| w.is_mouse_button_pressed(button))
                .unwrap_or(false)
        }

        /// 该键当前是否处于按下状态。
        pub fn mouse_down(&self, button: i32) -> bool {
            self.inner
                .as_ref()
                .map(|w| w.is_mouse_button_down(button))
                .unwrap_or(false)
        }

        /// 该键本帧是否刚松开（边沿）。
        pub fn mouse_released(&self, button: i32) -> bool {
            self.inner
                .as_ref()
                .map(|w| w.is_mouse_button_released(button))
                .unwrap_or(false)
        }

        /// 该键当前是否处于松开状态。
        pub fn mouse_up(&self, button: i32) -> bool {
            self.inner
                .as_ref()
                .map(|w| w.is_mouse_button_up(button))
                .unwrap_or(false)
        }

        /// 枚举当前会话可见的显示器（坐标已归一化到虚拟桌面）。
        pub fn enumerate_monitors(&mut self) -> Result<Vec<Monitor>, String> {
            let list = self.get_mut()?.enumerate_monitors().map_err(|e| e.to_string())?;
            Ok(list
                .into_iter()
                .map(|m| Monitor {
                    x: m.x,
                    y: m.y,
                    width: m.width,
                    height: m.height,
                    work_x: m.work_x,
                    work_y: m.work_y,
                    work_width: m.work_width,
                    work_height: m.work_height,
                })
                .collect())
        }
    }

    impl Drop for Wallpaper {
        fn drop(&mut self) {
            // 上游 `AttachWindow` 的 Drop 会做恢复；这里只把 Option 置空，
            // 让它正常走自己的析构（显式 detach 时已经 take 走，不会重复）。
            self.inner = None;
        }
    }

    /// 已启动的全局输入转发会话。
    ///
    /// 内部是 wallopino 的 `ForwardingController`：一个低层钩子线程 + 一个
    /// 转发线程，捕获的键鼠事件被翻译成普通 Windows 消息投给壁纸窗口。
    pub struct Forwarding {
        inner: Option<wallopino::ForwardingController>,
    }

    /// 启动全局输入转发。
    ///
    /// - `hwnd`：接收转发消息的目标窗口
    /// - `target_class`：`Some("Chrome_WidgetWin_1")` 之类——目标窗口自身不处理
    ///   输入时，搜一个指定窗口类的子窗口作为实际目标
    /// - `mouse` / `keyboard`：分别开启鼠标 / 键盘捕获
    pub fn forward(
        hwnd: isize,
        target_class: Option<&str>,
        mouse: bool,
        keyboard: bool,
    ) -> Result<Forwarding, String> {
        let fwd = wallopino::EventForwarder::new(hwnd, target_class, mouse, keyboard)
            .map_err(|e| e.to_string())?;
        let ctl = fwd.forward_events().map_err(|e| e.to_string())?;
        Ok(Forwarding { inner: Some(ctl) })
    }

    impl Forwarding {
        fn get(&self) -> Result<&wallopino::ForwardingController, String> {
            self.inner
                .as_ref()
                .ok_or_else(|| "forwarder 已 exit".to_string())
        }

        /// 暂停转发（钩子仍装着，事件丢弃）。
        pub fn pause(&self) -> Result<(), String> {
            self.get()?.pause();
            Ok(())
        }

        /// 恢复转发。
        pub fn resume(&self) -> Result<(), String> {
            self.get()?.resume();
            Ok(())
        }

        /// 当前是否在转发。
        pub fn is_forwarding(&self) -> bool {
            self.inner
                .as_ref()
                .map(|c| c.is_forwarding())
                .unwrap_or(false)
        }

        /// 终止转发会话（卸载钩子 + 停线程）。
        pub fn exit(&mut self) -> Result<(), String> {
            let c = self
                .inner
                .take()
                .ok_or_else(|| "forwarder 已 exit".to_string())?;
            c.exit().map_err(|e| e.to_string())
        }
    }

    impl Drop for Forwarding {
        fn drop(&mut self) {
            // `ForwardingController` 的 Drop 会通知转发线程退出；这里只置空。
            self.inner = None;
        }
    }

    /// 当前系统是否支持动态壁纸（恒 `true`，保留给上层做能力探测）。
    pub fn supports_dynamic_wallpaper() -> bool {
        wallopino::AttachWindow::supports_dynamic_wallpaper()
    }

    /// 当前系统是否支持多显示器壁纸。
    pub fn supports_multi_monitor() -> bool {
        wallopino::AttachWindow::supports_multi_monitor()
    }

    /// 独立枚举显示器（不建立壁纸会话）。
    ///
    /// 内部会走一次 `AttachWindow::initialize()`——它会给 Progman 发
    /// `0x052C` 强制创建 WorkerW，属于轻量副作用，可重复调用。
    pub fn enumerate_monitors() -> Result<Vec<Monitor>, String> {
        let mut w = wallopino::AttachWindow::initialize().map_err(|e| e.to_string())?;
        let list = w.enumerate_monitors().map_err(|e| e.to_string())?;
        Ok(list
            .into_iter()
            .map(|m| Monitor {
                x: m.x,
                y: m.y,
                width: m.width,
                height: m.height,
                work_x: m.work_x,
                work_y: m.work_y,
                work_width: m.work_width,
                work_height: m.work_height,
            })
            .collect())
    }
}

#[cfg(windows)]
pub use imp::*;
