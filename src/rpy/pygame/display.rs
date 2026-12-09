//! pygame.display 绑定（2026-10-24 自 native_pygame.rs 拆分；body 原样搬运）。
#![allow(unused_imports)]
use rustpython_derive::{pymodule, pyclass, FromArgs};
use crate::rpy::{bridge, args};
use crate::rpy::pygame::pygame::{PySurface, PySurfaceSession, PyScreen, PyScreenSession, PyColor};
use rustpython_vm::{
    PyObjectRef, Py, PyPayload, PyRef, PyResult, VirtualMachine,
    function::{FuncArgs, PyComparisonValue},
    types::{Comparable, Constructor, PyComparisonOp, Representable},
    builtins::{PyModule, PyStr, PyStrRef, PyType},
};
use std::cell::Cell;
#[pymodule]
    pub mod display {
        use crate::rpy::pygame::pygame::PyScreen;
        use crate::rpy::bridge;
        use crate::rpy::args::SfPoint;
        use rustpython_derive::FromArgs;
        use rustpython_vm::convert::TryFromObject;
        use rustpython_vm::{
            PyObjectRef, PyPayload, PyRef, PyResult, VirtualMachine,
            builtins::{PyStr, PyTupleRef, PyStrRef},
        };

        // ── 窗口旗标（locals::display 透传；set_mode 当前收下不解析，前向兼容）──
        #[pyattr]
        pub(crate) const RESIZABLE: u32 = starfish_pygame::display::RESIZABLE;
        #[pyattr]
        pub(crate) const FULLSCREEN: u32 = starfish_pygame::display::FULLSCREEN;
        #[pyattr]
        pub(crate) const NOFRAME: u32 = starfish_pygame::display::NOFRAME;
        #[pyattr]
        pub(crate) const HIDDEN: u32 = starfish_pygame::display::HIDDEN;
        #[pyattr]
        pub(crate) const ALWAYS_ON_TOP: u32 = starfish_pygame::display::ALWAYS_ON_TOP;
        #[pyattr]
        pub(crate) const TRANSPARENT: u32 = starfish_pygame::display::TRANSPARENT;
        // ⚠️ 渲染后端位（VULKAN/DIRECTX/METAL/OPENGLES/OPENGL）已剔除
        //（2026-11-16 拆步装配批次定约）——后端选择走
        // pygame.render.GpuSettings(backends=...)；透明窗直接用
        // TRANSPARENT 位（DX12 推导自动承载）

        /// set_mode(size, flags=0, surface_settings=None,
        /// gpu_settings=None, gui=False) → Screen 占位（真身由宿主壳
        /// 先行装配，此处记录需求；flags 批次 O 落地——位集/序列翻译到
        /// 运行时窗口旗标（apply_window_flags：RESIZABLE/FULLSCREEN/
        /// NOFRAME 即时生效，创建期旗标垫底收下）；settings = pygame.
        /// render 的 SurfaceSettings/GpuSettings 对象——**仅首次 GPU
        /// 装配消费**（交换链重开不吃新配置），None = 平台默认；
        /// gui=True = 装配后自动初始化 pygame.egui（旧 egui.init 口
        /// 退役——不传即无 gui，非 gui 案例启动零成本）。
        #[derive(FromArgs)]
        struct SetModeArgs {
            #[pyarg(any)]
            size: SfPoint,
            #[pyarg(any, optional)]
            flags: Option<PyObjectRef>,
            #[pyarg(named, optional)]
            surface_settings: Option<PyObjectRef>,
            #[pyarg(named, optional)]
            gpu_settings: Option<PyObjectRef>,
            #[pyarg(named, optional)]
            gui: Option<bool>,
        }

        /// flags 实参 → 位集（int 位掩码或 [位, ...] 序列，pygame 两形态）
        fn flags_bits(flags: &PyObjectRef, vm: &VirtualMachine) -> PyResult<u32> {
            if let Ok(bits) = u32::try_from_object(vm, flags.clone()) {
                return Ok(bits);
            }
            let parts: Vec<u32> = vm.extract_elements_with(flags, |o| {
                u32::try_from_object(vm, o.clone())
                    .map_err(|_| vm.new_type_error("flags 项应为 int 旗标位"))
            })?;
            Ok(parts.into_iter().fold(0u32, |acc, b| acc | b))
        }

        #[pyfunction]
        fn set_mode(args: SetModeArgs, vm: &VirtualMachine) -> PyResult<PyRef<PyScreen>> {
            // 启动诊断（单行打点：脚本 set_mode 的落地耗时）
            let t = starfish_std::debug::Stopwatch::now();
            // 完整窗口请求（批次 O + 尺寸扩展）：尺寸跟随（set_size）+
            // 旗标运行时生效（apply_window_request）
            let bits = match &args.flags {
                Some(f) => flags_bits(f, vm)?,
                None => 0,
            };
            bridge::devlog(&format!(
                "[pygame] display.set_mode {:?} 旗标 {bits:#b}（真身由宿主壳装配）",
                (args.size.0, args.size.1)
            ));
            // 脚本级 GPU/表面配置注入（kwargs → 暂存——下一次 GPU 装
            // 配 take 消费；对象类型不符 = TypeError）
            let surface = match args.surface_settings {
                Some(o) => Some(
                    o.downcast::<crate::rpy::pygame::render::render::PySurfaceSettings>()
                        .map_err(|_| {
                            vm.new_type_error(
                                "surface_settings 须 pygame.render.SurfaceSettings 对象",
                            )
                        })?
                        .inner
                        .clone(),
                ),
                None => None,
            };
            let gpu = match args.gpu_settings {
                Some(o) => Some(
                    o.downcast::<crate::rpy::pygame::render::render::PyGpuSettings>()
                        .map_err(|_| {
                            vm.new_type_error(
                                "gpu_settings 须 pygame.render.GpuSettings 对象",
                            )
                        })?
                        .inner
                        .clone(),
                ),
                None => None,
            };
            // 装配分流（2026-11-16 拆步装配批次）：native = 脚本期真装
            // 配（set_mode_blocking——settings kwargs/env 在此真消费，
            // 宿主先行装配已删）；wasm = 窗口请求 + 宿主先行装配（无阻
            // 塞模型——settings 走 env/pack 构建期面）。已装配 = 幂等直
            // 返回（重复 set_mode 是窗口请求语义，走 apply_window_
            // request 的调用方不经过此口）
            let size = (args.size.0.max(0) as u32, args.size.1.max(0) as u32);
            #[cfg(not(target_arch = "wasm32"))]
            {
                if starfish_pygame::display::screen(None).is_none() {
                    starfish_pygame::display::set_mode_blocking(size, bits, surface, gpu)
                        .map_err(|e| vm.new_runtime_error(e))?;
                } else {
                    starfish_pygame::display::apply_window_request(size, bits);
                }
            }
            #[cfg(target_arch = "wasm32")]
            {
                starfish_pygame::display::set_pending_settings(surface, gpu);
                starfish_pygame::display::apply_window_request(size, bits);
            }
            // gui=True = 装配后自动初始化 pygame.egui（旧 egui.init 口
            // 退役——幂等可重复 set_mode；未请求 = 零成本跳过）
            if args.gui.unwrap_or(false) {
                #[cfg(feature = "gui")]
                {
                    crate::rpy::pygame_gui::runtime::init(vm)?;
                }
                #[cfg(not(feature = "gui"))]
                {
                    return Err(vm.new_runtime_error(
                        "set_mode(gui=True) 需 gui feature 构建（cargo build --features gui）",
                    ));
                }
            }
            bridge::devlog(&format!(
                "[set_mode] 落地 {}ms",
                t.ms()
            ));
            Ok(PyScreen {
                id: "main".to_string(),
            }
            .into_ref(&vm.ctx))
        }

        /// create_window(size=(w,h), flags=0, id="win2") -> Screen：**多
        /// 窗口建窗 + per-id 装配**（返回新 Screen 绘制终点——render/
        /// raw_render/flip 独立，非主窗 fill/draw_ui 同样按 id 路由）。
        /// ⚠️ 构建未启用 multi-window feature 或平台不在白名单（仅
        /// windows）时抛 RuntimeError（we 层 feature 白名单 + 编译期
        /// compile_error 把关）；"main" 为主窗保留 id；已装配重复建 =
        /// id 冲突 Err。
        #[pyfunction]
        fn create_window(
            args: CreateWindowArgs,
            vm: &VirtualMachine,
        ) -> PyResult<PyRef<PyScreen>> {
            if !starfish_pygame::display::multi_window_supported() {
                return Err(vm.new_runtime_error(format!(
                    "多窗口不支持当前构建/平台（平台 = {}）——\
                     multi-window feature 需 windows 目标构建",
                    starfish_pygame::display::platform()
                )));
            }
            let sp = args.size.unwrap_or(SfPoint(400, 300));
            let size = (sp.0.max(0) as u32, sp.1.max(0) as u32);
            let bits = match &args.flags {
                Some(f) => flags_bits(f, vm)?,
                None => 0,
            };
            let id = args.id.unwrap_or_else(|| "win2".to_string());
            // 编译期分支：底层口仅 windows + multi-window feature 构建存
            // 在（we 白名单 compile_error 把关）——其余构建恒 Err（运行
            // 时抛错语义保留——用户定约）
            #[cfg(all(feature = "multi-window", target_os = "windows"))]
            {
                starfish_pygame::display::create_window_id(id.clone(), size, bits)
                    .map_err(|e| vm.new_runtime_error(e))?;
                starfish_pygame::display::create_screen_for(&id, None, None)
                    .map_err(|e| vm.new_runtime_error(e))?;
                Ok(PyScreen { id }.into_ref(&vm.ctx))
            }
            #[cfg(not(all(feature = "multi-window", target_os = "windows")))]
            {
                Err(vm.new_runtime_error(format!(
                    "多窗口不支持当前构建/平台（PLATFORM = {}）——multi-window \
                     feature 需 windows 目标构建",
                    starfish_pygame::display::platform()
                )))
            }
        }

        /// create_window 收参
        #[derive(FromArgs)]
        struct CreateWindowArgs {
            #[pyarg(any, optional)]
            size: Option<SfPoint>,
            #[pyarg(any, optional)]
            flags: Option<PyObjectRef>,
            #[pyarg(named, optional)]
            id: Option<String>,
        }

        #[pyfunction]
        fn flip(_vm: &VirtualMachine) {
            starfish_pygame::display::flip();
        }

        /// set_opacity(v)：窗口整体不透明度（0.0 透明 .. 1.0 不透明）。
        /// 桌宠/悬浮件形态；与 TRANSPARENT 创建旗标正交（后者让 alpha 0
        /// 区域透出桌面，前者调窗口整体 alpha）。
        #[pyfunction]
        fn set_opacity(opacity: f32, _vm: &VirtualMachine) {
            starfish_pygame::display::set_opacity(opacity)
        }

        /// set_caption(title)：窗口标题。
        #[pyfunction]
        fn set_caption(title: PyStrRef, vm: &VirtualMachine) -> PyResult<()> {
            let t = title
                .to_str()
                .ok_or_else(|| vm.new_value_error("标题含非 UTF-8 字符"))?;
            starfish_pygame::display::set_caption(t);
            Ok(())
        }

        /// set_orientation(orientation)：请求屏幕方向（2026-11-12 竖屏
        /// 应用支持）。orientation = "portrait" / "landscape" /
        /// "sensor_portrait" / "sensor_landscape" / "sensor" /
        /// "full_sensor" / "unspecified"。Android 实装（Activity 级旋转
        /// ——运行时覆盖 manifest，宿主 configChanges 含 orientation 时
        /// 只重表面）；桌面/web = no-op；OHOS = 站桩 Err。
        #[pyfunction]
        fn set_orientation(orientation: PyStrRef, vm: &VirtualMachine) -> PyResult<()> {
            let o = orientation
                .to_str()
                .ok_or_else(|| vm.new_value_error("方向名含非 UTF-8 字符"))?;
            starfish_pygame::display::set_orientation(o)
                .map_err(|e| vm.new_runtime_error(e))
        }

        /// set_click_through(enable)：鼠标事件穿透开关（点击落到下层
        /// 窗口——桌宠形态配套；穿透设计稿 M1。⚠️ 穿透后窗口收不到
        /// 任何鼠标事件——恢复须脚本逻辑/外部通道，防自锁）。
        /// ⚠️ feature `click-through` 门控——未启用构建无此 API
        /// （ImportError = 编译期即知平台/构建不支持）。
        #[cfg(feature = "click-through")]
        #[pyfunction]
        fn set_click_through(enable: bool, vm: &VirtualMachine) -> PyResult<()> {
            starfish_pygame::display::set_click_through(enable)
                .map_err(|e| vm.new_runtime_error(e))
        }

        /// get_click_through() -> bool：窗口当前是否鼠标穿透（OS 位读回）。
        #[cfg(feature = "click-through")]
        #[pyfunction]
        fn get_click_through(_vm: &VirtualMachine) -> bool {
            starfish_pygame::display::get_click_through()
        }

        /// set_skip_taskbar(enable)：任务栏（Dock）隐藏开关（桌宠形态
        /// 配套——Win=WS_EX_TOOLWINDOW 位切换（Alt+Tab 一并隐藏）、
        /// macOS=Dock 级 setActivationPolicy 切换；Linux Wayland 站桩
        /// Err。⚠️ feature `skip-taskbar` 门控——未启用构建无此 API）。
        #[cfg(feature = "skip-taskbar")]
        #[pyfunction]
        fn set_skip_taskbar(enable: bool, vm: &VirtualMachine) -> PyResult<()> {
            starfish_pygame::display::set_skip_taskbar(enable)
                .map_err(|e| vm.new_runtime_error(e))
        }

        /// get_skip_taskbar() -> bool：窗口当前是否任务栏隐藏（OS 状态
        /// 读回；stub 平台恒 False）。
        #[cfg(feature = "skip-taskbar")]
        #[pyfunction]
        fn get_skip_taskbar(_vm: &VirtualMachine) -> bool {
            starfish_pygame::display::get_skip_taskbar()
        }

        /// set_window_visible(id, visible)：按 id 显隐窗口（多窗口）。
        /// 引擎没有销毁窗口的 API，"关闭面板" = 隐藏——面板窗口常驻，
        /// 靠这条口子弹出/收起。
        #[pyfunction]
        fn set_window_visible(id: String, visible: bool, vm: &VirtualMachine) -> PyResult<()> {
            starfish_pygame::display::set_window_visible(&id, visible)
                .map_err(|e| vm.new_runtime_error(e))
        }

        /// get_window_visible(id) -> bool | None：读回窗口可见性
        /// （None = 该 id 没有窗口）。
        #[pyfunction]
        fn get_window_visible(id: String, _vm: &VirtualMachine) -> Option<bool> {
            starfish_pygame::display::window_visible(&id)
        }

        /// set_window_pos(id, x, y)：按 id 移动窗口（逻辑像素，左上角）。
        /// 多屏场景 (0,0) = 主屏左上；负值可落到副屏。
        #[pyfunction]
        fn set_window_pos(id: String, x: i32, y: i32, vm: &VirtualMachine) -> PyResult<()> {
            starfish_pygame::display::set_window_pos(&id, x, y)
                .map_err(|e| vm.new_runtime_error(e))
        }

        /// set_window_size(id, w, h)：按 id 改窗口尺寸（逻辑像素）。
        #[pyfunction]
        fn set_window_size(id: String, w: u32, h: u32, vm: &VirtualMachine) -> PyResult<()> {
            starfish_pygame::display::set_window_size(&id, w, h)
                .map_err(|e| vm.new_runtime_error(e))
        }

        /// focus_window(id)：把该窗口抬到最前并抢焦点（面板弹出后要能
        /// 立刻接键盘——壁纸主窗 click-through，永远拿不到焦点）。
        #[pyfunction]
        fn focus_window(id: String, vm: &VirtualMachine) -> PyResult<()> {
            starfish_pygame::display::focus_window(&id).map_err(|e| vm.new_runtime_error(e))
        }

        /// set_window_title(id, title)：按 id 改窗口标题。
        #[pyfunction]
        fn set_window_title(id: String, title: String, vm: &VirtualMachine) -> PyResult<()> {
            starfish_pygame::display::set_window_title(&id, &title)
                .map_err(|e| vm.new_runtime_error(e))
        }

        /// window_count() -> int：已建窗口数（"main" 之外的多窗口数）。
        #[pyfunction]
        fn window_count(_vm: &VirtualMachine) -> usize {
            starfish_pygame::display::window_count()
        }

        /// set_corner_radius(radius)：窗口圆角半径（物理像素；0 = 直角）。
        /// 跨平台口子——不支持的平台是空实现（调用不报错、读回 0）；当前
        /// 仅 Windows 真实现（关 DWM 默认圆角 + SetWindowRgn 裁剪，硬边
        /// 无抗锯齿，改窗口尺寸后要重设）。`set_skip_taskbar(True)` 默认
        /// 把圆角清零，要圆角请在其后再调本函数。
        #[pyfunction]
        fn set_corner_radius(radius: u32, _vm: &VirtualMachine) {
            starfish_pygame::display::set_corner_radius(radius);
        }

        /// get_corner_radius() -> int：窗口当前圆角半径（物理像素；stub
        /// 平台恒 0）。
        #[pyfunction]
        fn get_corner_radius(_vm: &VirtualMachine) -> u32 {
            starfish_pygame::display::get_corner_radius()
        }

        /// set_tray(icon, tooltip="", menu=None) 收参（icon = 离屏
        /// Surface——RGBA 回读慢路径；menu = [(id, label), ...] 平铺——
        /// 收 PyObjectRef 列表手工拆元组，RP FromArgs 不支持元组列表）。
        #[cfg(feature = "tray")]
        #[derive(FromArgs)]
        struct TraySetArgs {
            /// 图标（离屏 Surface——Screen 背板不回读）
            icon: PyRef<crate::rpy::pygame::pygame::PySurface>,
            /// 悬停提示（缺省无）
            #[pyarg(any, optional)]
            tooltip: Option<PyStrRef>,
            /// 平铺菜单项 (id, label) 列表（缺省/空表 = 纯图标）
            #[pyarg(any, optional)]
            menu: Option<Vec<PyObjectRef>>,
        }

        /// set_tray(icon, tooltip="", menu=None)：安装（或替换）系统托盘
        /// 图标（桌宠形态配套——左键=trayclick 事件、右键=弹菜单、菜单
        /// 点击=traymenu 事件，经 pygame.event.get() 上浮。⚠️ feature
        /// `tray` 门控——未启用构建无此 API）。
        #[cfg(feature = "tray")]
        #[pyfunction]
        fn set_tray(args: TraySetArgs, vm: &VirtualMachine) -> PyResult<()> {
            let tooltip = match &args.tooltip {
                Some(t) => t
                    .to_str()
                    .ok_or_else(|| vm.new_value_error("提示文本含非 UTF-8 字符"))?,
                None => "",
            };
            let mut menu: Vec<(String, String)> = Vec::new();
            for item in args.menu.unwrap_or_default() {
                let tuple = PyTupleRef::try_from_object(vm, item)
                    .map_err(|_| vm.new_type_error("menu 项须为 (id, label) 元组"))?;
                if tuple.len() != 2 {
                    return Err(vm.new_value_error(format!(
                        "menu 项须为二元组 (id, label)，收到 {} 元",
                        tuple.len()
                    )));
                }
                let id: PyStrRef = tuple
                    .get(0)
                    .cloned()
                    .ok_or_else(|| vm.new_value_error("menu 项索引越界"))?
                    .downcast::<PyStr>()
                    .map_err(|_| vm.new_type_error("菜单 id 须为 str"))?;
                let label: PyStrRef = tuple
                    .get(1)
                    .cloned()
                    .ok_or_else(|| vm.new_value_error("menu 项索引越界"))?
                    .downcast::<PyStr>()
                    .map_err(|_| vm.new_type_error("菜单文本须为 str"))?;
                let id = id
                    .to_str()
                    .ok_or_else(|| vm.new_value_error("菜单 id 含非 UTF-8 字符"))?
                    .to_owned();
                let label = label
                    .to_str()
                    .ok_or_else(|| vm.new_value_error("菜单文本含非 UTF-8 字符"))?
                    .to_owned();
                menu.push((id, label));
            }
            starfish_pygame::display::set_tray(&args.icon.surface, tooltip, &menu)
                .map_err(|e| vm.new_runtime_error(e))
        }

        /// remove_tray()：移除托盘图标（未安装时空操作）。
        #[cfg(feature = "tray")]
        #[pyfunction]
        fn remove_tray(vm: &VirtualMachine) -> PyResult<()> {
            starfish_pygame::display::remove_tray().map_err(|e| vm.new_runtime_error(e))
        }

        /// quit()：关闭显示（清窗口/屏句柄；pygame 标准对——可与 init 态
        /// 配合做"重开窗口"生命周期）。
        #[pyfunction]
        fn quit(_vm: &VirtualMachine) {
            starfish_pygame::display::quit();
        }

        /// map_point(x, y) -> (lx, ly)：物理点 → 逻辑点（窗口/屏的呈现
        /// 映射逆变换——等比缩放 + 居中）。脚本自处理原始触点/外部坐标
        /// 时用（泵层事件坐标已自动映射，常规事件流无需此口）。
        #[pyfunction]
        fn map_point(x: f64, y: f64, _vm: &VirtualMachine) -> (f64, f64) {
            starfish_pygame::display::map_point(x, y)
        }
    }

pub(crate) use display::module_def;
