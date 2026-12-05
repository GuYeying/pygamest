//! pygame.render 绑定：SurfaceSettings（set_mode 创建期愿望：present_mode /
//! clear_color / MSAA / 格式）+ 显式相机（game_camera_* 构造族——**值对象**
//! 无会话状态）+ **底层资源两入口**（ResourceAccess
//! 建资源 + 主屏 RenderSurface 查询）与 raw_render 直绘会话。
//!
//! 定约（域分层 v4，2026-12-03）：**相机 per-call**——Camera 为唯一
//! 相机类型（PyCamera/双类型并存退役），构造后作为 `camera=` 参数
//! 逐次传给 gfxdraw 绘制 API（draw_batch/draw_surface/draw_spine/
//! draw_ozz_*）；`camera=None` = 像素正交域（中心原点、y 向上）。
//! 会话级 `screen.set_camera` / `gfxdraw.set_camera` 已退役（隐藏状态 =
//! 静默漂移）。pygame 图元 API 恒像素域（pack None 段内置换算，不读
//! 相机）；raw 段顶点 NDC 直通。**render.init 已退役**：创建期愿望走
//! SurfaceSettings（传 set_mode 的 surface_settings=）。**内容层混合/剔除
//! 已参数化**（2026-11-27）：blend 走 draw_batch/draw_surface 的 blend= kwarg、
//! 剔除随 buf.cull（2026-11-28）——set_blend_mode/set_cull_mode 已删除。
//!
//! 批次 C/D（暴露面收缩定约）：**wgpu 裸对象（Device/Queue/Buffer/
//! TextureView）零出 Python 界**——自建管线走 ResourceAccess 包装
//!（shader/buffer/mesh/bind_group/pipeline 安全收参：布局预设、枚举
//! 字符串）；自定义管线遵循**全局相机定约**（group0/b0 = 64B 列主
//! mat4 MVP——`write_camera_mvp(buf)` 帧内写入）即自动吃全局相机；
//! `with screen.raw_render() as p:` 直绘会话（命令记录 → 目标提交
//! 时点经 OverlayCtx 回放，恒在游戏内容之上）。

use rustpython_derive::pymodule;

#[pymodule]
pub(crate) mod render {
    use rustpython_derive::{pyclass, FromArgs};
    use rustpython_vm::convert::TryFromObject;
    use rustpython_vm::{
        Py, PyPayload, PyObjectRef, PyRef, PyResult, VirtualMachine,
        types::Constructor, builtins::PyType,
    };

    use crate::rpy::pygame::math::math::PyMat4;
    use crate::rpy::pygame::pygame::PySurface;

    use starfish_pygame::render as sf;
    use starfish_render::pipeline::{CullMode, DepthMode, BlendMode};
    use starfish_render::render_resource_access::RenderResourceAccess;
    use std::sync::Arc;

    // ── 绑定层工具（Debug 兜底宏 / kwargs 可选参数解析）──────────

    /// pyclass Debug 兜底（透明句柄——不泄内部类型）
    macro_rules! pydbg {
        ($t:ty, $s:expr) => {
            impl std::fmt::Debug for $t {
                fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                    f.write_str($s)
                }
            }
        };
    }

    /// kwargs 可选参数解析（FuncArgs 手动形态——RustPython pyfunction
    /// 的裸 Option 参数不自动可选，坑位记录：可选参数一律 kwargs）
    fn kw_bool(
        args: &rustpython_vm::function::FuncArgs,
        vm: &VirtualMachine,
        key: &str,
    ) -> Option<bool> {
        use rustpython_vm::convert::TryFromBorrowedObject;
        args.kwargs
            .get(key)
            .and_then(|o| bool::try_from_borrowed_object(vm, o).ok())
    }

    /// kwargs 整数解析（同 kw_bool 形态）
    fn kw_int(
        args: &rustpython_vm::function::FuncArgs,
        vm: &VirtualMachine,
        key: &str,
    ) -> Option<i64> {
        use rustpython_vm::convert::TryFromBorrowedObject;
        args.kwargs
            .get(key)
            .and_then(|o| i64::try_from_borrowed_object(vm, o).ok())
    }

    /// kwargs 浮点解析（int/float 均收）
    fn kw_f64(
        args: &rustpython_vm::function::FuncArgs,
        vm: &VirtualMachine,
        key: &str,
    ) -> Option<f64> {
        args.kwargs.get(key).and_then(|o| {
            rustpython_vm::function::ArgIntoFloat::try_from_object(vm, o.clone())
                .ok()
                .map(|f| f.into_float())
        })
    }

    /// kwargs 字符串解析
    fn kw_str(
        args: &rustpython_vm::function::FuncArgs,
        _vm: &VirtualMachine,
        key: &str,
    ) -> Option<String> {
        args.kwargs.get(key).and_then(|o| {
            o.downcast_ref::<rustpython_vm::builtins::PyStr>()
                .and_then(|s| s.to_str())
                .map(|s| s.to_owned())
        })
    }

    // ── Camera：唯一相机类型的 Python 形态（域分层 v3——构造经模块
    //    函数；旧 PyCamera/双类型并存已退役）────────────────────────

    /// GameCamera（letterbox 内聚——MVP/坐标映射/裁剪全在内部）。
    /// 构造经 game_camera_ortho / game_camera_perspective。
    #[derive(Clone, Debug, PyPayload)]
    #[pyattr]
    #[pyclass(module = "pygame.render", name = "GameCamera", unhashable = true)]
    pub(crate) struct PyGameCamera(
        pub(crate) std::cell::Cell<starfish_pygame::camera::Camera>,
    );

    #[pyclass]
    impl PyGameCamera {
        /// 替换视图矩阵（3D 位姿）。
        #[pymethod]
        fn with_view(
            zelf: PyRef<Self>,
            view: PyRef<PyMat4>,
            vm: &VirtualMachine,
        ) -> PyRef<Self> {
            Self(std::cell::Cell::new(
                zelf.0.get().clone().with_view(view.0.get()),
            ))
            .into_ref(&vm.ctx)
        }

        /// letterbox 内聚 MVP（唯一上传量）= 投影×视图×present_fit。
        /// 脚本侧所有 mvp() 消费同域（write_camera_mvp / 自绘系数）。
        #[pymethod]
        fn mvp(&self, vm: &VirtualMachine) -> PyRef<PyMat4> {
            PyMat4(std::cell::Cell::new(self.0.get().mvp())).into_ref(&vm.ctx)
        }


        /// raw_mvp() -> Mat4：**无 letterbox 的原始投影×视图**（自建管线配自管相机的原始量——2026-11-16 类型补齐；区别于 mvp() 的 fit 组合形态）。
        #[pymethod]
        fn raw_mvp(&self, vm: &VirtualMachine) -> PyRef<PyMat4> {
            PyMat4(std::cell::Cell::new(self.0.get().raw_mvp())).into_ref(&vm.ctx)
        }

        /// 物理点 → 逻辑点。
        #[pymethod]
        fn physical_to_logical(
            &self,
            x: f64,
            y: f64,
            vm: &VirtualMachine,
        ) -> PyResult<PyObjectRef> {
            let (lx, ly) = self.0.get().physical_to_logical(x, y);
            Ok(vm.ctx.new_tuple(vec![
                vm.ctx.new_float(lx).into(),
                vm.ctx.new_float(ly).into(),
            ]).into())
        }

        /// resize 物理视口（返回新 GameCamera——Camera 是 Copy）。
        #[pymethod]
        fn resized(&self, pw: u32, ph: u32, vm: &VirtualMachine) -> PyRef<Self> {
            let mut cam = self.0.get();
            cam.resize((pw, ph));
            Self(std::cell::Cell::new(cam)).into_ref(&vm.ctx)
        }
    }

    // ── GameCamera 构造（模块函数）────────────────────────────────

    /// 2D 正交 GameCamera（letterbox 内聚）。
    #[pyfunction]
    fn game_camera_ortho(
        lw: u32,
        lh: u32,
        pw: u32,
        ph: u32,
        vm: &VirtualMachine,
    ) -> PyRef<PyGameCamera> {
        PyGameCamera(std::cell::Cell::new(
            starfish_pygame::camera::Camera::ortho((lw, lh), (pw, ph)),
        ))
        .into_ref(&vm.ctx)
    }

    /// 3D 透视 GameCamera（letterbox 内聚）。
    #[pyfunction]
    fn game_camera_perspective(
        fov_deg: f32,
        lw: u32,
        lh: u32,
        pw: u32,
        ph: u32,
        near: f32,
        far: f32,
        vm: &VirtualMachine,
    ) -> PyRef<PyGameCamera> {
        PyGameCamera(std::cell::Cell::new(
            starfish_pygame::camera::Camera::perspective(fov_deg, (lw, lh), (pw, ph), near, far),
        ))
        .into_ref(&vm.ctx)
    }

    // ── GPU/表面配置（set_mode kwargs 承载——2026-11-16）──────────

    /// GpuSettings —— GPU 装配配置（pygame.display.set_mode 的
    /// `gpu_settings=` kwargs 承载；**从平台默认起手**应用字段——
    /// Android 默认 GL 等平台特判保留）。仅首次 GPU 装配消费（交换链
    /// 重开不吃新配置）。
    #[derive(PyPayload)]
    #[pyattr]
    #[pyclass(module = "pygame.render", name = "GpuSettings", unhashable = true)]
    pub(crate) struct PyGpuSettings {
        pub(crate) inner: starfish_render::settings::GpuSettings,
    }

    impl std::fmt::Debug for PyGpuSettings {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("GpuSettings(<gpu 装配配置>)")
        }
    }

    /// GpuSettings 收参（全可选 kwargs——未传项保持平台默认）
    #[derive(FromArgs)]
    pub(crate) struct GpuSettingsArgs {
        /// 后端族："all" / "vulkan" / "dx12" / "metal" / "gl"（逗号
        /// 组合 "vulkan,gl"）
        #[pyarg(named, optional)]
        backends: Option<String>,
        /// 适配器偏好："high_performance"（默认）/ "low_energy"
        #[pyarg(named, optional)]
        power_preference: Option<String>,
        /// 内存策略："performance"（默认——分配器保池）/ "memory_usage"
        ///（省内存——频繁回收，空项目运存优化主口）
        #[pyarg(named, optional)]
        memory_hints: Option<String>,
        /// DX12 呈现系统："hwnd"（默认）/ "visual"（DirectComposition
        /// 逐像素透明专属）
        #[pyarg(named, optional)]
        dx12_swapchain_kind: Option<String>,
    }

    #[pyclass(with(Constructor))]
    impl PyGpuSettings {}

    impl Constructor for PyGpuSettings {
        type Args = GpuSettingsArgs;

        fn py_new(
            _cls: &Py<PyType>,
            args: Self::Args,
            vm: &VirtualMachine,
        ) -> PyResult<Self> {
            // 平台默认起手（Android 默认 GL 等特判保留）
            let mut g = starfish_render::settings::GpuSettings::default();
            if let Some(b) = &args.backends {
                let mut set = wgpu::Backends::empty();
                for part in b.split(|c| c == ',' || c == '+' || c == '|') {
                    set |= match part.trim() {
                        "all" => wgpu::Backends::all(),
                        "vulkan" => wgpu::Backends::VULKAN,
                        "dx12" => wgpu::Backends::DX12,
                        "metal" => wgpu::Backends::METAL,
                        "gl" | "gles" | "opengl" => wgpu::Backends::GL,
                        "" => wgpu::Backends::empty(),
                        other => {
                            return Err(vm.new_value_error(format!(
                                "backends 未识别：{other:?}（all/vulkan/dx12/metal/gl——逗号组合）"
                            )));
                        }
                    };
                }
                if !set.is_empty() {
                    g.backends = set;
                }
            }
            if let Some(p) = &args.power_preference {
                g.power_preference = match p.as_str() {
                    "high_performance" => wgpu::PowerPreference::HighPerformance,
                    "low_power" | "low_energy" => wgpu::PowerPreference::LowPower,
                    "none" => wgpu::PowerPreference::None,
                    other => {
                        return Err(vm.new_value_error(format!(
                            "power_preference 未识别：{other:?}（high_performance/low_power/none）"
                        )));
                    }
                };
            }
            if let Some(m) = &args.memory_hints {
                g.memory_hints = match m.as_str() {
                    "performance" => wgpu::MemoryHints::Performance,
                    "memory_usage" => wgpu::MemoryHints::MemoryUsage,
                    other => {
                        return Err(vm.new_value_error(format!(
                            "memory_hints 未识别：{other:?}（performance/memory_usage）"
                        )));
                    }
                };
            }
            if let Some(k) = &args.dx12_swapchain_kind {
                g.dx12_swapchain_kind = match k.as_str() {
                    "hwnd" => wgpu::Dx12SwapchainKind::DxgiFromHwnd,
                    "visual" => wgpu::Dx12SwapchainKind::DxgiFromVisual,
                    other => {
                        return Err(vm.new_value_error(format!(
                            "dx12_swapchain_kind 未识别：{other:?}（hwnd/visual）"
                        )));
                    }
                };
            }
            Ok(PyGpuSettings { inner: g })
        }
    }

    /// SurfaceSettings —— 表面/交换链配置（set_mode 的
    /// `surface_settings=` kwargs 承载）。仅首次 GPU 装配消费。
    #[derive(PyPayload)]
    #[pyattr]
    #[pyclass(module = "pygame.render", name = "SurfaceSettings", unhashable = true)]
    pub(crate) struct PySurfaceSettings {
        pub(crate) inner: starfish_render::settings::SurfaceSettings,
    }

    impl std::fmt::Debug for PySurfaceSettings {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("SurfaceSettings(<表面/交换链配置>)")
        }
    }

    /// SurfaceSettings 收参（全可选 kwargs——未传项保持默认）
    #[derive(FromArgs)]
    pub(crate) struct SurfaceSettingsArgs {
        /// 呈现模式："fifo"（默认，三端通吃）/ "fifo_relaxed" /
        /// "mail_box" / "immediate"（后两者桌面低延迟，移动端/Web 回退）
        #[pyarg(named, optional)]
        present_mode: Option<String>,
        /// 交换链帧数（默认 2——每帧画布 MB 级内存；1 = 更省内存 +
        /// 更高撕裂概率）
        #[pyarg(named, optional)]
        desired_maximum_frame_latency: Option<u32>,
        /// MSAA 采样数（1 = 关闭；4 = 常用——渲染进表面的管线须同
        /// sample_count 建）
        #[pyarg(named, optional)]
        sample_count: Option<u32>,
        /// 清屏色（归一化 [r,g,b,a]——**内容层填充 quad 可删，pass 数
        /// 2→1**；缺省 None = 引擎黑。案例：clear_color=[28/255, 34/255,
        /// 46/255, 1.0]）
        #[pyarg(named, optional)]
        clear_color: Option<Vec<f32>>,
        /// 透明合成："pre_multiplied" / "post_multiplied" / "opaque" /
        /// "auto"（默认 None = 引擎定——透明窗口走 TRANSPARENT 旗标
        /// 自动 PreMultiplied，勿手动覆盖）
        #[pyarg(named, optional)]
        alpha_mode: Option<String>,
        /// 交换链颜色格式（None = 引擎定；"rgba8unorm" / "bgra8unorm"
        /// / "rgba8unorm_srgb" / "bgra8unorm_srgb"）
        #[pyarg(named, optional)]
        color_format: Option<String>,
        /// 深度格式（None = 引擎定；"depth24plus" / "depth32float" /
        /// "depth24plus_stencil8"）
        #[pyarg(named, optional)]
        depth_format: Option<String>,
    }

    #[pyclass(with(Constructor))]
    impl PySurfaceSettings {}

    impl Constructor for PySurfaceSettings {
        type Args = SurfaceSettingsArgs;

        fn py_new(
            _cls: &Py<PyType>,
            args: Self::Args,
            vm: &VirtualMachine,
        ) -> PyResult<Self> {
            let mut s = starfish_render::settings::SurfaceSettings::default();
            if let Some(p) = &args.present_mode {
                s.present_mode = match p.as_str() {
                    "fifo" => wgpu::PresentMode::Fifo,
                    "fifo_relaxed" => wgpu::PresentMode::FifoRelaxed,
                    "mail_box" => wgpu::PresentMode::Mailbox,
                    "immediate" => wgpu::PresentMode::Immediate,
                    "auto_no_vsync" => wgpu::PresentMode::AutoNoVsync,
                    other => {
                        return Err(vm.new_value_error(format!(
                            "present_mode 未识别：{other:?}（fifo/fifo_relaxed/mail_box/immediate/auto_no_vsync）"
                        )));
                    }
                };
            }
            if let Some(n) = args.desired_maximum_frame_latency {
                if n == 0 || n > 8 {
                    return Err(vm.new_value_error(format!(
                        "desired_maximum_frame_latency 须 1..=8，得 {n}"
                    )));
                }
                s.desired_maximum_frame_latency = n;
            }
            if let Some(n) = args.sample_count {
                if ![1, 2, 4, 8].contains(&n) {
                    return Err(vm.new_value_error(format!(
                        "sample_count 须 1/2/4/8，得 {n}"
                    )));
                }
                s.sample_count = n;
            }
            if let Some(cc) = &args.clear_color {
                s.clear_color = Some([cc[0] as f32, cc[1] as f32, cc[2] as f32, cc[3] as f32]);
            }
            let parse_format = |name: &str| -> Option<wgpu::TextureFormat> {
                match name {
                    "rgba8unorm" => Some(wgpu::TextureFormat::Rgba8Unorm),
                    "bgra8unorm" => Some(wgpu::TextureFormat::Bgra8Unorm),
                    "rgba8unorm_srgb" => Some(wgpu::TextureFormat::Rgba8UnormSrgb),
                    "bgra8unorm_srgb" => Some(wgpu::TextureFormat::Bgra8UnormSrgb),
                    _ => None,
                }
            };
            let parse_depth = |name: &str| -> Option<wgpu::TextureFormat> {
                match name {
                    "depth24plus" => Some(wgpu::TextureFormat::Depth24Plus),
                    "depth32float" => Some(wgpu::TextureFormat::Depth32Float),
                    "depth24plus_stencil8" => {
                        Some(wgpu::TextureFormat::Depth24PlusStencil8)
                    }
                    _ => None,
                }
            };
            if let Some(a) = &args.alpha_mode {
                s.alpha_mode = Some(match a.as_str() {
                    "pre_multiplied" => wgpu::CompositeAlphaMode::PreMultiplied,
                    "post_multiplied" => wgpu::CompositeAlphaMode::PostMultiplied,
                    "opaque" => wgpu::CompositeAlphaMode::Opaque,
                    "auto" => wgpu::CompositeAlphaMode::Auto,
                    other => {
                        return Err(vm.new_value_error(format!(
                            "alpha_mode 未识别：{other:?}（pre_multiplied/post_multiplied/opaque/auto）"
                        )));
                    }
                });
            }
            if let Some(f) = &args.color_format {
                s.color_format = Some(parse_format(f).ok_or_else(|| {
                    vm.new_value_error(format!(
                        "color_format 未识别：{f:?}（rgba8unorm/bgra8unorm/rgba8unorm_srgb/bgra8unorm_srgb）"
                    ))
                })?);
            }
            if let Some(f) = &args.depth_format {
                s.depth_format = Some(parse_depth(f).ok_or_else(|| {
                    vm.new_value_error(format!(
                        "depth_format 未识别：{f:?}（depth24plus/depth32float/depth24plus_stencil8）"
                    ))
                })?);
            }
            Ok(PySurfaceSettings { inner: s })
        }
    }

    // ── 相机构造（模块函数；域分层 v3——camera_ortho/camera_perspective/
    //    camera_mvp 兜底口已退役，全走 game_camera_* 单一构造族）────

    /// 呈现拟合矩阵（NDC 域 clip 空间仿射）——**自管相机的 letterbox
    /// 对齐口**：write_buffer 直写矩阵的自绘管线，引擎无法拦截组合，
    /// 脚本自行左乘即与主绘制同一映射
    ///（`present_fit().mul_mat4(自管相机.mvp())`）。桌面/全屏恒等，
    /// Android 窗口化把自绘内容收进居中画布
    #[pyfunction]
    fn present_fit(vm: &VirtualMachine) -> PyRef<PyMat4> {
        PyMat4(std::cell::Cell::new(
            starfish_pygame::display::get_screen().present_fit(),
        ))
        .into_ref(&vm.ctx)
    }

    /// surface_format() -> str：主 surface 当前颜色格式名（"rgba8unorm"
    /// / "bgra8unorm" / ...——自绘管线 format= 对齐用；wasm 浏览器
    /// WebGPU 的 canvas 格式与 native 不同，自建管线须与本口对齐）
    #[pyfunction]
    fn surface_format(_vm: &VirtualMachine) -> PyResult<String> {
        let fmt = starfish_pygame::display::get_screen().color_format();
        Ok(format!("{fmt:?}").to_lowercase())
    }

    // ── set_blend_mode / set_cull_mode 已删除（2026-11-28——错误桩退役：
    //    blend 走 draw_batch/draw_surface 逐次 kwarg，剔除随 buf.cull，
    //    旧名调用即 AttributeError）──


    // ══════════════════════════════════════════════════════════════
    // 批次 C：底层资源两入口（ResourceAccess 建资源 + 主屏查询）
    // ══════════════════════════════════════════════════════════════

    /// 资源访问（**两入口之一**——自建管线的建造工厂）。经
    /// `pygame.render.access()` 取：主屏版（默认颜色格式 = 交换链格式
    ///——平台漂移：Web/macOS Bgra8、Windows Rgba8）；offscreen=True
    /// 为离屏版（恒 Rgba8——管线与目标格式严格配对，wgpu 硬约束）。
    #[derive(PyPayload)]
    #[pyattr]
    #[pyclass(module = "pygame.render", name = "ResourceAccess", unhashable = true)]
    pub(crate) struct PyResourceAccess {
        access: Arc<RenderResourceAccess>,
    }

    /// access(offscreen=False) -> ResourceAccess（须 set_mode 后；
    /// offscreen 为 kwargs 可选）
    #[pyfunction]
    fn access(
        args: rustpython_vm::function::FuncArgs,
        vm: &VirtualMachine,
    ) -> PyResult<PyRef<PyResourceAccess>> {
        let gpu = sf::gpu_info()
            .ok_or_else(|| vm.new_runtime_error("GPU 未就绪（须先 pygame.display.set_mode）"))?;
        let access = if kw_bool(&args, vm, "offscreen").unwrap_or(false) {
            gpu.offscreen_access
        } else {
            gpu.access
        };
        Ok(PyResourceAccess { access }.into_ref(&vm.ctx))
    }

    // ── FromArgs 收参结构（可选参数规范形态——裸 Option 不自动可选坑）──

    /// access.shader(wgsl, label=None)
    #[derive(FromArgs)]
    pub(crate) struct ShaderArgs {
        #[pyarg(any)]
        wgsl: String,
        #[pyarg(any, optional)]
        label: Option<String>,
    }

    /// access.buffer(size, label=None)
    #[derive(FromArgs)]
    pub(crate) struct BufferArgs {
        #[pyarg(any)]
        size: u64,
        #[pyarg(any, optional)]
        label: Option<String>,
        /// usage = "uniform"（默认）| "indirect" | "storage"
        #[pyarg(any, optional)]
        usage: Option<String>,
    }

    /// access.update_mesh(mesh, vertices, indices=None)
    #[derive(FromArgs)]
    pub(crate) struct UpdateMeshArgs {
        #[pyarg(any)]
        mesh: PyRef<PyMesh>,
        #[pyarg(any)]
        vertices: PyObjectRef,
        #[pyarg(any, optional)]
        indices: Option<PyObjectRef>,
    }

    /// update_mesh_vertex_bytes(mesh, data) 收参——**原始字节顶点更新**
    /// （f32 LE 直喂——compute/voxelis 平铺出口的零转换通路；与
    /// update_mesh_index_bytes 同级对称，2026-11-20 体素动态 mesh
    /// 批次：RP 逐 float 转换 = remesh 卡帧残余主源）
    #[derive(FromArgs)]
    pub(crate) struct UpdateMeshVertexBytesArgs {
        #[pyarg(any)]
        mesh: PyRef<PyMesh>,
        #[pyarg(any)]
        data: PyObjectRef,
    }

    /// update_mesh_index_bytes(mesh, data, format="u16") 收参——原始字
    /// 节索引更新（u32 大 mesh 通路；format 可选缺省 u16）
    #[derive(FromArgs)]
    pub(crate) struct UpdateMeshIndexBytesArgs {
        #[pyarg(any)]
        mesh: PyRef<PyMesh>,
        #[pyarg(any)]
        data: PyObjectRef,
        #[pyarg(any, optional)]
        format: Option<String>,
    }

    /// mesh_builder(layout, vertices, ...) 收参——layout = 格式名列表
    #[derive(FromArgs)]
    pub(crate) struct MeshBuilderArgs {
        #[pyarg(any)]
        layout: Vec<String>,
        /// float 列表（全 float 布局便捷形态）
        #[pyarg(any, optional)]
        vertices: Option<PyObjectRef>,
        /// 原始字节（任意格式混用形态——struct.pack / numpy.tobytes）
        #[pyarg(named, optional)]
        vertices_bytes: Option<PyObjectRef>,
        /// 预分配零填 float 数（compute 直写目标——copy_mesh_vertices
        /// 供数；旧 mesh_builder 口保留，render.md 文档同款）
        #[pyarg(named, optional)]
        floats: Option<usize>,
        #[pyarg(any, optional)]
        indices: Option<PyObjectRef>,
        /// 原始字节索引（高级口——LE 字节直喂 + index_format 显式格式；
        /// 大 mesh / struct.pack 通路，越界校验调用方自担）
        #[pyarg(named, optional)]
        index_bytes: Option<PyObjectRef>,
        /// 索引格式："u16"（默认）/ "u32"——index_bytes 必配；indices
        /// 列表口恒 u16（0..=65535——大 mesh 用 index_bytes）
        #[pyarg(named, optional)]
        index_format: Option<String>,
        #[pyarg(named, optional)]
        label: Option<String>,
        /// 实例步进（GPU 粒子——每实例一粒）
        #[pyarg(named, default = false)]
        instance: bool,
    }

    /// access.bind_group(bindings, label=None)
    #[derive(FromArgs)]
    pub(crate) struct BindGroupArgs {
        #[pyarg(any)]
        bindings: PyObjectRef,
        #[pyarg(any, optional)]
        label: Option<String>,
    }

    /// access.pipeline(shader, mesh, bind_groups,
    /// topo="triangles", cull="none",
    /// depth_mode=None, depth_write=None, blend=None,
    /// wireframe=False, alpha_to_coverage=False,
    /// vertex_entry=None, fragment_entry=None, label=None)
    #[derive(FromArgs)]
    pub(crate) struct PipelineArgs {
        #[pyarg(any)]
        shader: PyRef<PyShader>,
        #[pyarg(any)]
        mesh: PyRef<PyMesh>,
        #[pyarg(any)]
        bind_groups: PyObjectRef,
        #[pyarg(any, optional)]
        topo: Option<String>,
        #[pyarg(any, optional)]
        cull: Option<String>,
        /// 混合模式："alpha"（默认随 flavor）/ "opaque" / "additive" /
        /// "multiply" / "none"
        #[pyarg(any, optional)]
        blend: Option<String>,
        /// 深度写入（须 depth 已启用）
        #[pyarg(any, optional)]
        depth_write: Option<bool>,
        /// 深度模式："standard"（默认）/ "reverse" / "disabled"
        #[pyarg(any, optional)]
        depth_mode: Option<String>,
        /// GPU 线框模式（需 Features::POLYGON_MODE_LINE）
        #[pyarg(any, optional)]
        wireframe: Option<bool>,
        /// MSAA alpha-to-coverage（植被/alpha 裁切用）
        #[pyarg(any, optional)]
        alpha_to_coverage: Option<bool>,
        /// 顶点着色器入口名（默认 "vs_main"）
        #[pyarg(any, optional)]
        vertex_entry: Option<String>,
        /// 片元着色器入口名（默认 "fs_main"）
        #[pyarg(any, optional)]
        fragment_entry: Option<String>,
        #[pyarg(any, optional)]
        label: Option<String>,
    }

    /// access.compute_pipeline(shader, bind_groups, entry="cs_main",
    /// label=None)
    #[derive(FromArgs)]
    pub(crate) struct ComputePipelineArgs {
        #[pyarg(any)]
        shader: PyRef<PyShader>,
        #[pyarg(any)]
        bind_groups: PyObjectRef,
        #[pyarg(any, optional)]
        entry: Option<String>,
        #[pyarg(any, optional)]
        label: Option<String>,
    }

    /// access.sampler(mag="linear", min="linear", mipmap="linear",
    /// address="clamp", label=None)——四组字符串安全收参；address 同时
    /// 应用 u/v/w
    #[derive(FromArgs)]
    pub(crate) struct SamplerArgs {
        #[pyarg(any, optional)]
        mag: Option<String>,
        #[pyarg(any, optional)]
        min: Option<String>,
        #[pyarg(any, optional)]
        mipmap: Option<String>,
        #[pyarg(any, optional)]
        address: Option<String>,
        #[pyarg(any, optional)]
        label: Option<String>,
    }

    /// access.texture(size=(w,h), rgba=None, kind="sampled", label=None)
    #[derive(FromArgs)]
    pub(crate) struct TextureArgs {
        #[pyarg(any)]
        size: PyObjectRef,
        /// RGBA8 字节列表（w×h×4，0..=255）；None = 零填充
        #[pyarg(any, optional)]
        rgba: Option<PyObjectRef>,
        #[pyarg(any, optional)]
        kind: Option<String>,
        #[pyarg(any, optional)]
        label: Option<String>,
    }

    /// f32 列表 → LE bytes（顶点/uniform 打包共用）
    fn floats_to_bytes(obj: &PyObjectRef, vm: &VirtualMachine) -> PyResult<Vec<u8>> {
        // int 也收：顶点字面量惯用整数（与 mesh(vertices=) 同一口径）
        let vals: Vec<f64> = vm.extract_elements_with(obj, |o| {
            f64::try_from_object(vm, o.to_owned())
                .or_else(|_| i64::try_from_object(vm, o.to_owned()).map(|v| v as f64))
        })?;
        Ok(vals
            .iter()
            .flat_map(|v| (*v as f32).to_le_bytes())
            .collect())
    }

    /// wgpu::VertexFormat 变体名 → 枚举（snake_case 系统性映射——
    /// 覆盖全部 wgpu 支持格式，非硬编码列表）
    fn parse_vertex_format(name: &str) -> Option<wgpu::VertexFormat> {
        use wgpu::VertexFormat::*;
        Some(match name.to_ascii_lowercase().as_str() {
            "uint8x2" => Uint8x2,
            "uint8x4" => Uint8x4,
            "sint8x2" => Sint8x2,
            "sint8x4" => Sint8x4,
            "unorm8x2" => Unorm8x2,
            "unorm8x4" => Unorm8x4,
            "snorm8x2" => Snorm8x2,
            "snorm8x4" => Snorm8x4,
            "uint16x2" => Uint16x2,
            "uint16x4" => Uint16x4,
            "sint16x2" => Sint16x2,
            "sint16x4" => Sint16x4,
            "unorm16x2" => Unorm16x2,
            "unorm16x4" => Unorm16x4,
            "snorm16x2" => Snorm16x2,
            "snorm16x4" => Snorm16x4,
            "float16x2" => Float16x2,
            "float16x4" => Float16x4,
            "float32" => Float32,
            "float32x2" => Float32x2,
            "float32x3" => Float32x3,
            "float32x4" => Float32x4,
            "uint32" => Uint32,
            "uint32x2" => Uint32x2,
            "uint32x3" => Uint32x3,
            "uint32x4" => Uint32x4,
            "sint32" => Sint32,
            "sint32x2" => Sint32x2,
            "sint32x3" => Sint32x3,
            "sint32x4" => Sint32x4,
            "float64" => Float64,
            "float64x2" => Float64x2,
            "float64x3" => Float64x3,
            "float64x4" => Float64x4,
            _ => return None,
        })
    }

    /// 格式字节宽度（stride 校验）
    fn vertex_format_size(fmt: &wgpu::VertexFormat) -> u64 {
        use wgpu::VertexFormat::*;
        match fmt {
            Uint8x2 | Sint8x2 | Unorm8x2 | Snorm8x2 => 2,
            Uint8x4 | Sint8x4 | Unorm8x4 | Snorm8x4 => 4,
            Uint16x2 | Sint16x2 | Unorm16x2 | Snorm16x2 | Float16x2 => 4,
            Uint16x4 | Sint16x4 | Unorm16x4 | Snorm16x4 | Float16x4 => 8,
            Float32 | Uint32 | Sint32 => 4,
            Float32x2 | Uint32x2 | Sint32x2 => 8,
            Float32x3 | Uint32x3 | Sint32x3 => 12,
            Float32x4 | Uint32x4 | Sint32x4 => 16,
            Float64 => 8,
            Float64x2 => 16,
            Float64x3 => 24,
            Float64x4 => 32,
            // 标量 8 位 + wgpu 30 新增罕用格式（stride 校验用——兜底 4B）
            Uint8 | Sint8 | Unorm8 | Snorm8 => 1,
            _ => 4,
        }
    }

    /// (w, h) 二元组提取（texture size 收参）
    fn parse_size_2d(obj: &PyObjectRef, vm: &VirtualMachine) -> PyResult<(u32, u32)> {
        let elems: Vec<PyObjectRef> = vm.extract_elements_with(obj, |o| Ok(o.to_owned()))?;
        if elems.len() != 2 {
            return Err(vm.new_value_error("size 须为 (宽, 高) 二元组"));
        }
        let w = u32::try_from_object(vm, elems[0].clone())
            .map_err(|_| vm.new_type_error("宽须为非负整数"))?;
        let h = u32::try_from_object(vm, elems[1].clone())
            .map_err(|_| vm.new_type_error("高须为非负整数"))?;
        Ok((w, h))
    }

    fn parse_filter(s: &str) -> Option<wgpu::FilterMode> {
        match s {
            "linear" => Some(wgpu::FilterMode::Linear),
            "nearest" => Some(wgpu::FilterMode::Nearest),
            _ => None,
        }
    }

    fn parse_mipmap_filter(s: &str) -> Option<wgpu::MipmapFilterMode> {
        match s {
            "linear" => Some(wgpu::MipmapFilterMode::Linear),
            "nearest" => Some(wgpu::MipmapFilterMode::Nearest),
            _ => None,
        }
    }

    fn parse_address(s: &str) -> Option<wgpu::AddressMode> {
        match s {
            "clamp" => Some(wgpu::AddressMode::ClampToEdge),
            "repeat" => Some(wgpu::AddressMode::Repeat),
            "mirror" => Some(wgpu::AddressMode::MirrorRepeat),
            "border" => Some(wgpu::AddressMode::ClampToBorder),
            _ => None,
        }
    }

    #[pyclass]
    impl PyResourceAccess {
        /// shader(wgsl, label=None) -> Shader：WGSL 源码编译
        #[pymethod]
        fn shader(&self, args: ShaderArgs, vm: &VirtualMachine) -> PyResult<PyRef<PyShader>> {
            let m = self
                .access
                .shader_module_builder(args.wgsl)
                .build(args.label.as_deref());
            Ok(PyShader { inner: m }.into_ref(&vm.ctx))
        }

        /// buffer(size, label=None) -> Buffer：raw uniform 缓冲（字节自管
        /// ——自定义 struct 语义；相机定约 64B）。write 经本类 write_buffer。
        #[pymethod]
        fn buffer(&self, args: BufferArgs, vm: &VirtualMachine) -> PyResult<PyRef<PyBuffer>> {
            let usage = match args.usage.as_deref().unwrap_or("uniform") {
                "uniform" => wgpu::BufferUsages::UNIFORM,
                "indirect" => wgpu::BufferUsages::INDIRECT,
                // storage：+COPY_SRC（compute 写后经 encoder copy 到
                // uniform 供渲染读取的 GPU 闭环需要）
                "storage" => wgpu::BufferUsages::STORAGE
                    | wgpu::BufferUsages::COPY_SRC
                    | wgpu::BufferUsages::COPY_DST,
                other => {
                    return Err(vm.new_value_error(format!(
                        "usage 须为 uniform/indirect/storage，实际 {other:?}"
                    )))
                }
            } | wgpu::BufferUsages::COPY_DST;
            let b = self.access.create_raw_buffer(
                args.label.as_deref().or(Some("py_render_buffer")),
                args.size,
                usage,
            );
            Ok(PyBuffer { inner: b, size: args.size }.into_ref(&vm.ctx))
        }


        /// mesh_builder(layout, vertices, indices=None, label=None,
        /// instance=False) -> Mesh：**任意顶点布局**（不受预设限制——
        /// layout = wgpu::VertexFormat 变体名列表（snake_case），如
        /// `["float32x3", "float32x4", "float32x3"]` = pos+color+normal。
        /// 覆盖全部 wgpu 支持格式；vertices = **原始字节**（struct.pack
        /// / numpy.tobytes 形态——任意非 float 格式也能喂）。
        #[pymethod]
        fn mesh(
            &self,
            args: MeshBuilderArgs,
            vm: &VirtualMachine,
        ) -> PyResult<PyRef<PyMesh>> {
            // 布局解析（系统性名称映射——非硬编码列表）
            let mut formats = Vec::with_capacity(args.layout.len());
            let mut stride_bytes: u64 = 0;
            for name in &args.layout {
                let fmt = parse_vertex_format(name).ok_or_else(|| {
                    vm.new_value_error(format!(
                        "VertexFormat '{name}' 未识别（wgpu 变体名 snake_case，如 float32x3 / unorm8x4 / uint16x2）"
                    ))
                })?;
                stride_bytes += vertex_format_size(&fmt);
                formats.push(fmt);
            }
            if formats.is_empty() {
                return Err(vm.new_value_error("layout 不可为空"));
            }
            // 顶点字节
            let bytes: Vec<u8> = if let Some(a) = args
                .vertices_bytes
                .as_ref()
                .or(args.vertices.as_ref())
                .and_then(|o| o.downcast_ref::<PyArray>())
            {
                // Array 句柄：直接取视图，不逐元素进 py 堆
                if !matches!(a.dtype, ArrayDtype::F32) {
                    return Err(vm.new_value_error(format!(
                        "vertices 要 f32 的 Array（得 {}）；索引走 indices=",
                        a.dtype.name()
                    )));
                }
                a.view().to_vec()
            } else if let Some(b) = &args.vertices_bytes {
                b.try_bytes_like(vm, |b| b.to_vec())?
            } else if let Some(floats) = &args.vertices {
                let n: Vec<f64> = vm.extract_elements_with(floats, |o| {
                    f64::try_from_object(vm, o.to_owned())
                        .or_else(|_| i64::try_from_object(vm, o.to_owned()).map(|v| v as f64))
                })?;
                n.iter().flat_map(|v| (*v as f32).to_le_bytes()).collect()
            } else if let Some(nf) = args.floats {
                // 预分配零填缓冲（compute 直写目标——copy_mesh_vertices 供数）
                vec![0u8; nf * 4]
            } else {
                return Err(vm.new_value_error(
                    "vertices（float 列表 / bytes / floats 预分配数）必填其一",
                ));
            };
            if stride_bytes == 0 || bytes.is_empty() {
                return Err(vm.new_value_error(format!(
                    "vertices 为空（期望 stride {stride_bytes}B × N 顶点）"
                )));
            }
            if bytes.len() as u64 % stride_bytes != 0 {
                return Err(vm.new_value_error(format!(
                    "vertices {bytes_len}B 非 stride {stride_bytes}B 整数倍",
                    bytes_len = bytes.len()
                )));
            }
            let mut b = if args.instance {
                self.access
                    .mesh_builder_instance(formats, bytes)
                    .with_vertex_usages(wgpu::BufferUsages::COPY_DST)
            } else {
                self.access
                    .mesh_builder(formats, bytes)
                    .with_vertex_usages(wgpu::BufferUsages::COPY_DST)
            };
            if let Some(a) = args
                .index_bytes
                .as_ref()
                .or(args.indices.as_ref())
                .and_then(|o| o.downcast_ref::<PyArray>())
            {
                // Array 索引：dtype 定 index_format（显式 index_format 优先）
                let fmt = match args.index_format.as_deref() {
                    Some("u16") => wgpu::IndexFormat::Uint16,
                    Some("u32") => wgpu::IndexFormat::Uint32,
                    Some(o) => {
                        return Err(vm.new_value_error(format!(
                            "index_format 须 u16/u32，得 {o:?}"
                        )));
                    }
                    None => match a.dtype {
                        ArrayDtype::U16 => wgpu::IndexFormat::Uint16,
                        ArrayDtype::U32 => wgpu::IndexFormat::Uint32,
                        ArrayDtype::F32 => {
                            return Err(vm.new_value_error(
                                "索引 Array 须 u16/u32（f32 是顶点流）；用 to_u16()/to_u32()",
                            ));
                        }
                    },
                };
                b = b
                    .with_index_bytes(a.view().to_vec(), fmt)
                    .with_index_usages(wgpu::BufferUsages::COPY_DST);
            } else if let Some(ibytes) = &args.index_bytes {
                // 原始字节索引（高级口——LE 直喂 + 显式格式；越界调用方
                // 自担。>65535 顶点 / struct.pack 通路）
                let raw = ibytes.try_bytes_like(vm, |b| b.to_vec())?;
                let fmt = match args.index_format.as_deref() {
                    Some("u16") | None => wgpu::IndexFormat::Uint16,
                    Some("u32") => wgpu::IndexFormat::Uint32,
                    Some(o) => {
                        return Err(vm.new_value_error(format!(
                            "index_format 须 u16/u32，得 {o:?}"
                        )));
                    }
                };
                b = b
                    .with_index_bytes(raw, fmt)
                    .with_index_usages(wgpu::BufferUsages::COPY_DST);
            } else if let Some(idx) = args.indices {
                let idx: Vec<i64> =
                    vm.extract_elements_with(&idx, |o| i64::try_from_object(vm, o.to_owned()))?;
                if args.index_format.is_some() {
                    return Err(vm.new_value_error(
                        "index_format 仅配 index_bytes（indices 列表口恒 u16）",
                    ));
                }
                let mut u16s = Vec::with_capacity(idx.len());
                for i in idx {
                    u16s.push(u16::try_from(i).map_err(|_| {
                        vm.new_value_error(format!(
                            "索引越界（0..=65535）：{i}——大 mesh 走 index_bytes + index_format='u32'"
                        ))
                    })?);
                }
                b = b
                    .with_short_indices(u16s)
                    .with_index_usages(wgpu::BufferUsages::COPY_DST);
            }
            let m = b.build(args.label.as_deref(), None);
            Ok(PyMesh { inner: m }.into_ref(&vm.ctx))
        }

        /// bind_group(bindings, label=None) -> BindGroup：bindings =
        /// [(slot, kind, obj), ...]——kind "uniform"（obj=Buffer）/
        /// "texture"（obj=pygame.Surface，取其纹理视图）/"sampler"
        ///（obj=None，默认线性 clamp）。
        #[pymethod]
        fn bind_group(
            &self,
            args: BindGroupArgs,
            vm: &VirtualMachine,
        ) -> PyResult<PyRef<PyBindGroup>> {
            let bindings = args.bindings;
            let items: Vec<PyObjectRef> =
                vm.extract_elements_with(&bindings, |o| Ok(o.to_owned()))?;
            let mut b = self.access.bind_group_builder();
            for it in items {
                let elems: Vec<PyObjectRef> =
                    vm.extract_elements_with(&it, |o| Ok(o.to_owned()))?;
                if elems.len() != 3 {
                    return Err(vm.new_value_error("bindings 元素须为 (slot, kind, obj) 三元组"));
                }
                let slot = u32::try_from_object(vm, elems[0].clone())
                    .map_err(|_| vm.new_type_error("slot 须为整数"))?;
                let kind = elems[1]
                    .downcast_ref::<rustpython_vm::builtins::PyStr>()
                    .ok_or_else(|| vm.new_type_error("kind 须为字符串"))?
                    .to_str()
                    .ok_or_else(|| vm.new_value_error("kind 含非 UTF-8 字符"))?
                    .to_owned();
                let obj = elems[2].clone();
                match kind.as_str() {
                    "uniform" => {
                        let buf = obj
                            .downcast_ref::<PyBuffer>()
                            .ok_or_else(|| vm.new_type_error("\"uniform\" 绑定 obj 须为 Buffer"))?;
                        b = b.uniform_raw(slot, buf.inner.clone(), buf.size);
                    }
                    "texture" => {
                        // pygame.Surface（面纹理）或 Texture（access.texture
                        // 产物——自建/计算可写纹理同口）
                        if let Some(surf) = obj.downcast_ref::<PySurface>() {
                            b = b.texture_view(slot, surf.surface.texture_view());
                        } else if let Some(tex) = obj.downcast_ref::<PyTexture>() {
                            b = b.texture_view(slot, tex.default_view());
                        } else {
                            return Err(vm.new_type_error(
                                "\"texture\" 绑定 obj 须为 pygame.Surface 或 Texture",
                            ));
                        }
                    }
                    "texture_data" => {
                        // 数据纹理（VS texelFetch 通路——rgba32float 等
                        // 非 filterable 格式；obj 须为 access.texture
                        // kind="rgba32f" 产物）
                        let tex = obj.downcast_ref::<PyTexture>().ok_or_else(|| {
                            vm.new_type_error("\"texture_data\" 绑定 obj 须为 Texture")
                        })?;
                        b = b.texture_view_data(slot, tex.default_view());
                    }
                    "sampler" => {
                        // PySampler（access.sampler 产物）或 None（默认线性
                        // clamp——便捷形态）
                        let sp = obj.downcast_ref::<PySampler>();
                        let is_none =
                            obj.downcast_ref::<rustpython_vm::builtins::PyNone>().is_some();
                        let s = match (sp, is_none) {
                            (Some(sp), _) => sp.inner.clone(),
                            (None, true) => Arc::new(self.access.create_sampler(
                                "py_render_sampler",
                                &starfish_render::sampler_desc::SamplerDescriptor::linear_clamp(),
                            )),
                            _ => {
                                return Err(vm.new_type_error(
                                    "\"sampler\" 绑定 obj 须为 Sampler 或 None",
                                ))
                            }
                        };
                        b = b.sampler(slot, s);
                    }
                    "storage" | "storage_rw" => {
                        // 只读存储（顶点/片元/计算三态可见）与可写存储
                        //（仅计算段）——obj 须为 usage="storage" 的 Buffer
                        let buf = obj.downcast_ref::<PyBuffer>().ok_or_else(|| {
                            vm.new_type_error(format!(
                                "{kind:?} 绑定 obj 须为 Buffer（usage=\"storage\" 创建）"
                            ))
                        })?;
                        b = b.storage_raw(slot, buf.inner.clone(), kind == "storage");
                    }
                    other => {
                        return Err(vm.new_value_error(format!(
                            "kind 须为 uniform/texture/sampler/storage/storage_rw，实际 {other:?}"
                        )))
                    }
                }
            }
            let g = b.build(args.label.as_deref());
            Ok(PyBindGroup { inner: g }.into_ref(&vm.ctx))
        }

        /// pipeline(shader, mesh, bind_groups, topo="triangles",
        /// cull="none", depth=False, label=None) -> Pipeline：
        /// 管线按本 access 的默认颜色格式建（access() 对位目标格式）；
        /// 顶点布局取自 mesh。**深度契约**：depth=True 须配
        /// raw_render(depth=True)（管线深度目标与通道附件严格校验）。
        #[pymethod]
        fn pipeline(
            &self,
            args: PipelineArgs,
            vm: &VirtualMachine,
        ) -> PyResult<PyRef<PyPipeline>> {
            let bgs: Vec<PyRef<PyBindGroup>> =
                vm.extract_elements_with(&args.bind_groups, |o| {
                    o.clone()
                        .downcast::<PyBindGroup>()
                        .map_err(|_| vm.new_type_error("bind_groups 元素须为 bind_group() 产物"))
                })?;
            let topo = args.topo.as_deref().unwrap_or("triangles");
            let topo = match topo {
                "triangles" => wgpu::PrimitiveTopology::TriangleList,
                "lines" => wgpu::PrimitiveTopology::LineList,
                other => {
                    return Err(vm.new_value_error(format!(
                        "topo 须为 triangles/lines，实际 {other:?}"
                    )))
                }
            };
            let cull = args.cull.as_deref().unwrap_or("none");
            let cull = match cull {
                "none" => CullMode::None,
                "back" => CullMode::Back,
                "front" => CullMode::Front,
                other => {
                    return Err(vm.new_value_error(format!(
                        "cull 须为 none/back/front，实际 {other:?}"
                    )))
                }
            };
            // 统一 builder 基座（最中性默认：无深度/无剔除/alpha 混合）——
            // 全靠显式参数设置（flavor 已退役，2d/3d 只是不同的默认值组合）
            let mut b = self
                .access
                .render_pipeline_builder_2d(&args.shader.inner)
                .topology(topo)
                .cull(cull);

            // 深度：depth_mode 精细口（底层准确性——无简化缩写）
            if let Some(dm) = &args.depth_mode {
                b = match dm.as_str() {
                    "disabled" => b.depth_mode(DepthMode::Disabled),
                    "standard" => b.depth_mode(DepthMode::Standard),
                    "reverse" => b.depth_mode(DepthMode::Reverse),
                    other => {
                        return Err(vm.new_value_error(format!(
                            "depth_mode 须为 disabled/standard/reverse，实际 {other:?}"
                        )))
                    }
                };
            }
            if let Some(dw) = args.depth_write {
                b = b.depth_write(dw);
            }

            // 混合模式
            if let Some(bl) = &args.blend {
                let mode = match bl.as_str() {
                    "alpha" => BlendMode::Alpha,
                    "opaque" => BlendMode::Opaque,
                    "additive" => BlendMode::Additive,
                    "multiply" => BlendMode::Multiply,
                    "none" => BlendMode::None,
                    other => {
                        return Err(vm.new_value_error(format!(
                            "blend 须为 alpha/opaque/additive/multiply/none，实际 {other:?}"
                        )))
                    }
                };
                b = b.blend(mode);
            }

            // GPU 线框
            if let Some(wf) = args.wireframe {
                b = b.wireframe(wf);
            }

            // MSAA alpha-to-coverage
            if let Some(atc) = args.alpha_to_coverage {
                b = b.alpha_to_coverage(atc);
            }

            // 着色器入口
            if let Some(ve) = &args.vertex_entry {
                b = b.vertex_entry(ve.clone());
            }
            if let Some(fe) = &args.fragment_entry {
                b = b.fragment_entry(fe.clone());
            }

            let refs: Vec<&starfish_pygame::render::BindGroup> =
                bgs.iter().map(|g| &g.inner).collect();
            let p = b.build(&refs, &args.mesh.inner, args.label.as_deref());
            Ok(PyPipeline { inner: p }.into_ref(&vm.ctx))
        }

        /// write_buffer(buf, data)：data = 数值列表（LE f32 bytes）或
        /// **Mat4**（16 列主 floats 直写——raw_render 自管相机的正道：
        /// `ac.write_buffer(cam_buf, cam.mvp())`，零全局相机参与）。
        #[pymethod]
        fn write_buffer(
            &self,
            buf: PyRef<PyBuffer>,
            data: PyObjectRef,
            vm: &VirtualMachine,
        ) -> PyResult<()> {
            let bytes = if let Some(a) = data.downcast_ref::<PyArray>() {
                a.view().to_vec()
            } else if let Some(m) = data.downcast_ref::<PyMat4>() {
                m.0.get()
                    .to_cols_array()
                    .iter()
                    .flat_map(|f| f.to_le_bytes())
                    .collect()
            } else {
                floats_to_bytes(&data, vm)?
            };
            self.access.write_buffer(&buf.inner, 0, &bytes);
            Ok(())
        }

        /// write_buffer_u32(buf, ints)：u32 列表 → LE bytes（indirect
        /// 绘制参数等整数语义数据的写入口）
        #[pymethod]
        fn write_buffer_u32(
            &self,
            buf: PyRef<PyBuffer>,
            ints: PyObjectRef,
            vm: &VirtualMachine,
        ) -> PyResult<()> {
            let vals: Vec<u32> = vm.extract_elements_with(&ints, |o| {
                u32::try_from_object(vm, o.to_owned())
            })?;
            let bytes: Vec<u8> =
                vals.iter().flat_map(|v| v.to_le_bytes()).collect();
            self.access.write_buffer(&buf.inner, 0, &bytes);
            Ok(())
        }

        /// update_mesh(mesh, vertices, indices=None)：**动态几何**——
        /// 顶点（/索引）字节就地更新，免每帧重建 mesh（粒子/变形路径）。
        /// ⚠️ 容量以建时为准：顶点数不得超过 mesh() 建时的数量
        ///（超出 = wgpu 越界校验错；更大容量请重建）。
        #[pymethod]
        fn update_mesh(
            &self,
            args: UpdateMeshArgs,
            vm: &VirtualMachine,
        ) -> PyResult<()> {
            let bytes = if let Some(a) = args.vertices.downcast_ref::<PyArray>() {
                if !matches!(a.dtype, ArrayDtype::F32) {
                    return Err(vm.new_value_error(format!(
                        "vertices 要 f32 的 Array（得 {}）",
                        a.dtype.name()
                    )));
                }
                a.view().to_vec()
            } else {
                floats_to_bytes(&args.vertices, vm)?
            };
            self.access.write_vertex_buffer(&args.mesh.inner, &bytes);
            let idx_bytes: Option<Vec<u8>> = if let Some(a) = args
                .indices
                .as_ref()
                .and_then(|o| o.downcast_ref::<PyArray>())
            {
                if matches!(a.dtype, ArrayDtype::F32) {
                    return Err(vm.new_value_error(
                        "索引 Array 须 u16/u32（f32 是顶点流）",
                    ));
                }
                Some(a.view().to_vec())
            } else if let Some(idx) = args.indices {
                let idx: Vec<i64> =
                    vm.extract_elements_with(&idx, |o| {
                        i64::try_from_object(vm, o.to_owned())
                    })?;
                let mut u16s = Vec::with_capacity(idx.len());
                for i in idx {
                    u16s.push(u16::try_from(i).map_err(|_| {
                        vm.new_value_error(format!("索引越界（0..=65535）：{i}"))
                    })?);
                }
                Some(u16s.iter().flat_map(|v| v.to_le_bytes()).collect())
            } else {
                None
            };
            if let Some(mut bytes) = idx_bytes {
                // wgpu write_buffer 要求拷贝长度 4 字节对齐——u16 奇数个索引
                // 尾数补齐（缓冲建时已按 4 对齐，容量够）
                if bytes.len() % 4 != 0 {
                    let cap = args
                        .mesh
                        .inner
                        .index_buffer()
                        .map(|b| b.size() as usize)
                        .unwrap_or(0);
                    let pad = 4 - bytes.len() % 4;
                    if bytes.len() + pad > cap {
                        return Err(vm.new_value_error(format!(
                            "索引 {len}B 非 4 字节对齐且缓冲仅 {cap}B——请重建 mesh",
                            len = bytes.len()
                        )));
                    }
                    bytes.resize(bytes.len() + pad, 0);
                }
                self.access
                    .write_index_buffer(&args.mesh.inner, &bytes)
                    .map_err(|e| {
                        vm.new_value_error(format!("索引缓冲更新失败：{e:?}"))
                    })?;
            }
            Ok(())
        }

        #[pymethod]
        fn update_mesh_vertex_bytes(
            &self,
            args: UpdateMeshVertexBytesArgs,
            vm: &VirtualMachine,
        ) -> PyResult<()> {
            let (mesh, data) = (args.mesh, args.data);
            let bytes = data.try_bytes_like(vm, |b| b.to_vec())?;
            let cap = mesh.inner.vertex_buffer().size();
            let n = if bytes.len() as u64 > cap {
                starfish_debug::log_warn!(format!(
                    "[update_mesh_vertex_bytes] {len}B 超顶点缓冲 {cap}B——截断",
                    len = bytes.len()
                ));
                cap as usize
            } else {
                bytes.len()
            };
            self.access.write_vertex_buffer(&mesh.inner, &bytes[..n]);
            Ok(())
        }

        /// update_mesh_index_bytes(mesh, data, format="u16")：**原始字
        /// 节索引更新**（LE 直喂——u32 大 mesh / struct.pack 通路；
        /// update_mesh 的 indices 列表口恒 u16，本口补格式自由度）。
        /// ⚠️ 无索引 mesh 报 ValueError（index 建立须走 mesh() 的
        /// indices/index_bytes 口）；超容量截断告警。
        #[pymethod]
        fn update_mesh_index_bytes(
            &self,
            args: UpdateMeshIndexBytesArgs,
            vm: &VirtualMachine,
        ) -> PyResult<()> {
            let (mesh, data, format) = (args.mesh, args.data, args.format);
            let fmt = match format.as_deref() {
                Some("u16") | None => wgpu::IndexFormat::Uint16,
                Some("u32") => wgpu::IndexFormat::Uint32,
                Some(o) => {
                    return Err(vm.new_value_error(format!(
                        "format 须 u16/u32，得 {o:?}"
                    )));
                }
            };
            if mesh.inner.index_format() != Some(fmt) {
                return Err(vm.new_value_error(format!(
                    "index 格式不匹配（mesh = {:?}，传 {fmt:?}）——index 缓冲格式建时定死",
                    mesh.inner.index_format()
                )));
            }
            let bytes = data.try_bytes_like(vm, |b| b.to_vec())?;
            let cap = mesh
                .inner
                .index_buffer()
                .map(|b| b.size())
                .unwrap_or(0);
            let n = if bytes.len() as u64 > cap {
                starfish_debug::log_warn!(format!(
                    "[update_mesh_index_bytes] {len}B 超索引缓冲 {cap}B——截断",
                    len = bytes.len()
                ));
                cap as usize
            } else {
                bytes.len()
            };
            self.access
                .write_index_buffer(&mesh.inner, &bytes[..n])
                .map_err(|e| {
                    vm.new_value_error(format!("索引缓冲更新失败：{e:?}"))
                })?;
            Ok(())
        }

        /// sampler(mag="linear", min="linear", mipmap="linear",
        /// address="clamp", label=None) -> Sampler：采样器（字符串安全
        /// 收参；address 同时应用 u/v/w；compare 语义 v2 再放）
        #[pymethod]
        fn sampler(&self, args: SamplerArgs, vm: &VirtualMachine) -> PyResult<PyRef<PySampler>> {
            let err = |what: &str, s: &str| {
                vm.new_value_error(format!(
                    "{what} 取值非法：{s:?}（filter = linear/nearest；address = \
                     clamp/repeat/mirror/border）"
                ))
            };
            let mag_s = args.mag.as_deref().unwrap_or("linear");
            let min_s = args.min.as_deref().unwrap_or("linear");
            let mip_s = args.mipmap.as_deref().unwrap_or("linear");
            let addr_s = args.address.as_deref().unwrap_or("clamp");
            let mag = parse_filter(mag_s).ok_or_else(|| err("mag", mag_s))?;
            let min = parse_filter(min_s).ok_or_else(|| err("min", min_s))?;
            let mip = parse_mipmap_filter(mip_s).ok_or_else(|| err("mipmap", mip_s))?;
            let addr = parse_address(addr_s).ok_or_else(|| err("address", addr_s))?;
            let desc = starfish_render::sampler_desc::SamplerDescriptor::new(
                min, mag, mip, addr, addr, addr, None,
            );
            let s = self.access.create_sampler(
                args.label.as_deref().unwrap_or("py_render_sampler"),
                &desc,
            );
            Ok(PySampler { inner: Arc::new(s) }.into_ref(&vm.ctx))
        }

        /// texture(size=(w,h), rgba=None, kind="sampled", label=None)
        /// -> Texture：GPU 纹理（rgba = w×h×4 字节列表，None = 零填充；
        /// kind = "sampled"（rgba8 图像）| "rgba32f"（空数据纹理——GPU
        /// 侧 copy_buffer_to_texture 写入，bind_group "texture_data"
        /// 绑定，VS/FS texelFetch 读；compute_probe 大粒子 pos 通路）
        #[pymethod]
        fn texture(&self, args: TextureArgs, vm: &VirtualMachine) -> PyResult<PyRef<PyTexture>> {
            let (w, h) = parse_size_2d(&args.size, vm)?;
            let kind = args.kind.as_deref().unwrap_or("sampled");
            if kind == "rgba32f" {
                // 空数据纹理：CPU 不上传（零 rgba 合法且忽略）
                let tex = self.access.create_texture_data_2d(
                    args.label.as_deref().unwrap_or("py_render_texture_data"),
                    w,
                    h,
                    wgpu::TextureFormat::Rgba32Float,
                );
                return Ok(PyTexture {
                    texture: Arc::new(tex),
                }
                .into_ref(&vm.ctx));
            }
            if kind != "sampled" {
                return Err(vm.new_value_error(format!(
                    "kind 须为 sampled / rgba32f，实际 {kind:?}"
                )));
            }
            let bytes: Vec<u8> = match &args.rgba {
                Some(o) => vm.extract_elements_with(o, |x| {
                    u8::try_from_object(vm, x.clone())
                })?,
                None => vec![0u8; (w as usize) * (h as usize) * 4],
            };
            if bytes.len() != (w as usize) * (h as usize) * 4 {
                return Err(vm.new_value_error(format!(
                    "rgba 字节数 {} ≠ {w}×{h}×4",
                    bytes.len()
                )));
            }
            let image_data = starfish_render::resources::image::ImageData::rgba8(w, h, bytes)
                .map_err(|_| {
                    vm.new_value_error("rgba 字节数与尺寸不符")
                })?;
            let desc = sf::RenderTextureDescriptor::new(
                sf::RenderTextureSemantic::Color,
                sf::RenderTextureUsage::Sampled,
                sf::RenderTextureDim::D2,
                None,
                None,
            );
            let tex = self.access.create_texture_from_rgba8_2d(
                args.label.as_deref().unwrap_or("py_render_texture"),
                &image_data,
                desc,
            );
            Ok(PyTexture {
                texture: Arc::new(tex),
            }
            .into_ref(&vm.ctx))
        }

        /// compute_pipeline(shader, bind_groups, entry="cs_main",
        /// label=None) -> ComputePipeline：计算管线（bind_groups = 计算
        /// 布局声明；Dispatch 经 raw_compute 会话）
        #[pymethod]
        fn compute_pipeline(
            &self,
            args: ComputePipelineArgs,
            vm: &VirtualMachine,
        ) -> PyResult<PyRef<PyComputePipeline>> {
            let bgs: Vec<PyRef<PyBindGroup>> =
                vm.extract_elements_with(&args.bind_groups, |o| {
                    o.clone()
                        .downcast::<PyBindGroup>()
                        .map_err(|_| vm.new_type_error("bind_groups 元素须为 bind_group() 产物"))
                })?;
            let refs: Vec<&starfish_pygame::render::BindGroup> =
                bgs.iter().map(|g| &g.inner).collect();
            let p = self
                .access
                .compute_pipeline_builder(&args.shader.inner)
                .entry_point(args.entry.unwrap_or_else(|| "cs_main".into()))
                .build(&refs, args.label.as_deref());
            Ok(PyComputePipeline { inner: p }.into_ref(&vm.ctx))
        }
    }

    // ── 资源句柄（access.* 产物；透明句柄——wgpu 对象不出 Python 界）──

    /// WGSL 着色器（access.shader 产物）
    #[derive(PyPayload)]
    #[pyattr]
    #[pyclass(module = "pygame.render", name = "Shader", unhashable = true)]
    pub(crate) struct PyShader {
        inner: Arc<sf::ShaderModule>,
    }

    #[pyclass]
    impl PyShader {}

    /// raw uniform 缓冲（access.buffer 产物；透明句柄）
    #[derive(PyPayload)]
    #[pyattr]
    #[pyclass(module = "pygame.render", name = "Buffer", unhashable = true)]
    pub(crate) struct PyBuffer {
        inner: Arc<wgpu::Buffer>,
        size: u64,
    }

    #[pyclass]
    impl PyBuffer {
        /// size() -> int：缓冲字节容量（copy/update 守卫自查基准——2026-11-16 类型补齐）。
        #[pymethod]
        fn size(&self) -> u64 {
            self.size
        }

        /// usage() -> str：用途位集语义化（"uniform+copy_src" 等连字符形态）。
        #[pymethod]
        fn usage(&self) -> String {
            let u = self.inner.usage();
            let mut parts: Vec<&str> = Vec::new();
            if u.contains(wgpu::BufferUsages::UNIFORM) { parts.push("uniform"); }
            if u.contains(wgpu::BufferUsages::STORAGE) { parts.push("storage"); }
            if u.contains(wgpu::BufferUsages::INDIRECT) { parts.push("indirect"); }
            if u.contains(wgpu::BufferUsages::COPY_SRC) { parts.push("copy_src"); }
            if u.contains(wgpu::BufferUsages::COPY_DST) { parts.push("copy_dst"); }
            if u.contains(wgpu::BufferUsages::VERTEX) { parts.push("vertex"); }
            if u.contains(wgpu::BufferUsages::INDEX) { parts.push("index"); }
            parts.join("+")
        }
    }

    /// 顶点网格（access.mesh 产物；透明句柄——vertex_count 可查）
    #[derive(PyPayload)]
    #[pyattr]
    #[pyclass(module = "pygame.render", name = "Mesh", unhashable = true)]
    pub(crate) struct PyMesh {
        inner: sf::Mesh,
    }

    #[pyclass]
    impl PyMesh {
        /// vertex_count() -> int
        #[pymethod]
        fn vertex_count(&self) -> u32 {
            self.inner.vertex_count()
        }

        /// index_count() -> int（无索引 = 0）
        #[pymethod]
        fn index_count(&self) -> u32 {
            self.inner.index_count()
        }

        /// has_index_buffer() -> bool
        #[pymethod]
        fn has_index_buffer(&self) -> bool {
            self.inner.has_index_buffer()
        }

        /// index_format() -> str | None（"u16" / "u32"；无索引 = None）
        #[pymethod]
        fn index_format(&self, vm: &VirtualMachine) -> PyObjectRef {
            match self.inner.index_format() {
                Some(wgpu::IndexFormat::Uint16) => vm.ctx.new_str("u16").into(),
                Some(wgpu::IndexFormat::Uint32) => vm.ctx.new_str("u32").into(),
                None => vm.ctx.none(),
            }
        }

        /// index_buffer_size() -> int（字节容量；无索引 = 0——copy/
        /// update 守卫基准）
        #[pymethod]
        fn index_buffer_size(&self) -> u64 {
            match self.inner.index_buffer() {
                Some(b) => b.size(),
                None => 0,
            }
        }

        /// vertex_buffer_size() -> int（字节容量——copy 守卫基准）
        #[pymethod]
        fn vertex_buffer_size(&self) -> u64 {
            self.inner.vertex_buffer().size()
        }
    }

    // ── Array：Rust↔Python 大数据句柄（f32 / u16 / u32）──────────
    /// 元素类型（决定宽度与解码方式）。
    #[derive(Clone, Copy, PartialEq, Eq)]
    pub(crate) enum ArrayDtype {
        F32,
        U16,
        U32,
    }

    impl ArrayDtype {
        pub(crate) fn size(self) -> usize {
            match self {
                Self::F32 => 4,
                Self::U16 => 2,
                Self::U32 => 4,
            }
        }

        pub(crate) fn name(self) -> &'static str {
            match self {
                Self::F32 => "f32",
                Self::U16 => "u16",
                Self::U32 => "u32",
            }
        }

        pub(crate) fn parse(s: &str) -> Option<Self> {
            match s {
                "f32" | "float32" => Some(Self::F32),
                "u16" | "uint16" => Some(Self::U16),
                "u32" | "uint32" => Some(Self::U32),
                _ => None,
            }
        }
    }

    /// Array：大数据句柄——数据在 Rust（`Rc<Vec<u8>>`），py 侧只有一个
    /// 句柄。`slice()` 是视图（共享存储，零拷贝），只有 `bytes()` /
    /// `tolist()` 才发生拷贝。`ac.mesh` / `ac.update_mesh` /
    /// `ac.write_buffer` 直接认它，全程不产生逐元素 py 对象。
    #[derive(PyPayload)]
    #[pyattr]
    #[pyclass(module = "pygame.render", name = "Array", unhashable = true)]
    pub(crate) struct PyArray {
        pub(crate) data: std::rc::Rc<Vec<u8>>,
        /// 起始字节偏移（视图用）
        pub(crate) off: usize,
        /// 元素个数
        pub(crate) count: usize,
        pub(crate) dtype: ArrayDtype,
    }

    impl std::fmt::Debug for PyArray {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(f, "Array({} × {})", self.count, self.dtype.name())
        }
    }

    impl PyArray {
        /// 视图字节（不拷贝）。
        pub(crate) fn view(&self) -> &[u8] {
            let n = self.count * self.dtype.size();
            &self.data[self.off..self.off + n]
        }

        pub(crate) fn from_bytes(data: Vec<u8>, dtype: ArrayDtype) -> Self {
            let count = data.len() / dtype.size();
            Self {
                data: std::rc::Rc::new(data),
                off: 0,
                count,
                dtype,
            }
        }

        /// f32 切片 → Array（别的模块直接造句柄，不经 py 元素）
        pub(crate) fn from_f32(vm: &VirtualMachine, v: &[f32]) -> PyObjectRef {
            let mut bytes: Vec<u8> = Vec::with_capacity(v.len() * 4);
            for x in v {
                bytes.extend_from_slice(&x.to_le_bytes());
            }
            Self::from_bytes(bytes, ArrayDtype::F32).into_ref(&vm.ctx).into()
        }

        /// u32 切片 → Array
        pub(crate) fn from_u32(vm: &VirtualMachine, v: &[u32]) -> PyObjectRef {
            let mut bytes: Vec<u8> = Vec::with_capacity(v.len() * 4);
            for x in v {
                bytes.extend_from_slice(&x.to_le_bytes());
            }
            Self::from_bytes(bytes, ArrayDtype::U32).into_ref(&vm.ctx).into()
        }

        /// u16 切片 → Array（live2d / spine 的索引本来就是 u16）
        pub(crate) fn from_u16(vm: &VirtualMachine, v: &[u16]) -> PyObjectRef {
            let mut bytes: Vec<u8> = Vec::with_capacity(v.len() * 2);
            for x in v {
                bytes.extend_from_slice(&x.to_le_bytes());
            }
            Self::from_bytes(bytes, ArrayDtype::U16).into_ref(&vm.ctx).into()
        }

        /// 共享存储的子视图（零拷贝；给别的模块做逐命令/逐分段切片）
        pub(crate) fn window(&self, start: usize, count: usize) -> Self {
            Self {
                data: self.data.clone(),
                off: self.off + start * self.dtype.size(),
                count,
                dtype: self.dtype,
            }
        }

        /// 按 u32 读一个元素（区间表用；调用方保证 dtype 是 u32/u16）
        pub(crate) fn u32_at(&self, i: usize) -> u32 {
            self.elem(i) as u32
        }

        /// 按 f32 读一个元素（颜色表用）
        pub(crate) fn f32_at(&self, i: usize) -> f32 {
            self.elem(i) as f32
        }

        /// 整段 f32 视图 → Vec<f32>（别的模块要 Rust 切片时用，一次拷贝）
        pub(crate) fn to_f32_vec(&self) -> Vec<f32> {
            self.view()
                .chunks_exact(4)
                .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
                .collect()
        }

        fn norm(&self, i: i64, vm: &VirtualMachine) -> PyResult<usize> {
            let n = self.count as i64;
            let j = if i < 0 { n + i } else { i };
            if j < 0 || j >= n {
                Err(vm.new_index_error(format!(
                    "Array 下标 {i} 越界（共 {} 个）",
                    self.count
                )))
            } else {
                Ok(j as usize)
            }
        }

        fn elem(&self, i: usize) -> f64 {
            let s = self.dtype.size();
            let b = &self.data[self.off + i * s..self.off + (i + 1) * s];
            match self.dtype {
                ArrayDtype::F32 => f32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f64,
                ArrayDtype::U16 => u16::from_le_bytes([b[0], b[1]]) as f64,
                ArrayDtype::U32 => u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f64,
            }
        }
    }

    #[derive(FromArgs)]
    pub(crate) struct ArrayArgs {
        /// list[数] 或 bytes
        #[pyarg(any)]
        values: PyObjectRef,
        /// "f32"（默认）/ "u16" / "u32"；传 bytes 时必须给
        #[pyarg(named, optional)]
        dtype: Option<String>,
    }

    impl rustpython_vm::types::Constructor for PyArray {
        type Args = ArrayArgs;

        fn py_new(
            _cls: &rustpython_vm::Py<rustpython_vm::builtins::PyType>,
            args: Self::Args,
            vm: &VirtualMachine,
        ) -> PyResult<Self> {
            use rustpython_vm::builtins::PyBytes;
            use rustpython_vm::convert::TryFromObject;

            let dt = match args.dtype.as_deref() {
                None => ArrayDtype::F32,
                Some(s) => ArrayDtype::parse(s)
                    .ok_or_else(|| vm.new_value_error(format!("dtype 须 f32/u16/u32，得 {s:?}")))?,
            };
            if let Some(b) = args.values.downcast_ref::<PyBytes>() {
                let raw = b.as_bytes();
                if raw.len() % dt.size() != 0 {
                    return Err(vm.new_value_error(format!(
                        "bytes 长度 {} 不是 {} 字节的整数倍",
                        raw.len(),
                        dt.size()
                    )));
                }
                return Ok(Self::from_bytes(raw.to_vec(), dt));
            }
            let mut out: Vec<u8> = Vec::new();
            match dt {
                ArrayDtype::F32 => {
                    // int 也收：顶点字面量惯用整数（与 vertices= 老口一致）
                    let v: Vec<f64> = vm.extract_elements_with(&args.values, |o| {
                        f64::try_from_object(vm, o.to_owned()).or_else(|_| {
                            i64::try_from_object(vm, o.to_owned()).map(|v| v as f64)
                        })
                    })?;
                    out.reserve(v.len() * 4);
                    for x in v {
                        out.extend_from_slice(&(x as f32).to_le_bytes());
                    }
                }
                ArrayDtype::U16 => {
                    let v: Vec<i64> = vm
                        .extract_elements_with(&args.values, |o| i64::try_from_object(vm, o.to_owned()))?;
                    out.reserve(v.len() * 2);
                    for x in v {
                        let y = u16::try_from(x)
                            .map_err(|_| vm.new_value_error(format!("{x} 超出 u16 范围")))?;
                        out.extend_from_slice(&y.to_le_bytes());
                    }
                }
                ArrayDtype::U32 => {
                    let v: Vec<i64> = vm
                        .extract_elements_with(&args.values, |o| i64::try_from_object(vm, o.to_owned()))?;
                    out.reserve(v.len() * 4);
                    for x in v {
                        let y = u32::try_from(x)
                            .map_err(|_| vm.new_value_error(format!("{x} 超出 u32 范围")))?;
                        out.extend_from_slice(&y.to_le_bytes());
                    }
                }
            }
            Ok(Self::from_bytes(out, dt))
        }
    }

    #[pyclass(with(Constructor))]
    impl PyArray {
        /// dtype -> str（"f32" / "u16" / "u32"）
        #[pygetset]
        fn dtype(&self) -> String {
            self.dtype.name().to_owned()
        }

        /// len() -> int：元素个数。
        #[pymethod]
        fn len(&self) -> usize {
            self.count
        }

        /// at(i) -> 元素（f32 给 float，u16/u32 给 int；负下标从尾部算）
        #[pymethod]
        fn at(&self, i: i64, vm: &VirtualMachine) -> PyResult<PyObjectRef> {
            let j = self.norm(i, vm)?;
            let v = self.elem(j);
            Ok(match self.dtype {
                ArrayDtype::F32 => vm.ctx.new_float(v).into(),
                _ => vm.ctx.new_int(v as i64).into(),
            })
        }

        /// slice(start, count) -> Array：视图（共享存储，零拷贝）。
        #[pymethod]
        fn slice(&self, start: i64, count: i64, vm: &VirtualMachine) -> PyResult<PyRef<Self>> {
            let n = self.count as i64;
            if start < 0 || count < 0 || start + count > n {
                return Err(vm.new_index_error(format!("slice({start}, {count}) 超出 0..{n}")));
            }
            Ok(Self {
                data: self.data.clone(),
                off: self.off + start as usize * self.dtype.size(),
                count: count as usize,
                dtype: self.dtype,
            }
            .into_ref(&vm.ctx))
        }

        /// tolist() -> list：整份（才发生逐元素转换）。
        #[pymethod]
        fn tolist(&self, vm: &VirtualMachine) -> PyObjectRef {
            let items: Vec<PyObjectRef> = (0..self.count)
                .map(|i| {
                    let v = self.elem(i);
                    match self.dtype {
                        ArrayDtype::F32 => vm.ctx.new_float(v).into(),
                        _ => vm.ctx.new_int(v as i64).into(),
                    }
                })
                .collect();
            vm.ctx.new_list(items).into()
        }

        /// bytes() -> bytes：LE 原始字节（一次 memcpy）。
        #[pymethod]
        fn bytes(&self, vm: &VirtualMachine) -> PyObjectRef {
            vm.ctx.new_bytes(self.view().to_vec()).into()
        }

        /// chunks(n) -> list[bytes]：每块 n 个元素（大模型分块喂，不逐元素）。
        #[pymethod]
        fn chunks(&self, n: i64, vm: &VirtualMachine) -> PyResult<PyObjectRef> {
            if n <= 0 {
                return Err(vm.new_value_error("chunks(n) 的 n 要 > 0"));
            }
            let size = self.dtype.size();
            let step = n as usize;
            let mut out = Vec::new();
            let mut i = 0;
            while i < self.count {
                let take = step.min(self.count - i);
                let b = self.view()[i * size..(i + take) * size].to_vec();
                out.push(vm.ctx.new_bytes(b).into());
                i += take;
            }
            Ok(vm.ctx.new_list(out).into())
        }

        /// to_u16() -> Array[u16]：收窄（越界报错，不回绕）。
        #[pymethod]
        fn to_u16(&self, vm: &VirtualMachine) -> PyResult<PyRef<Self>> {
            let mut out: Vec<u8> = Vec::with_capacity(self.count * 2);
            for i in 0..self.count {
                let x = self.elem(i) as i64;
                let y = u16::try_from(x).map_err(|_| {
                    vm.new_value_error(format!("第 {i} 个元素 {x} 超出 u16（65535）——改用 to_u32"))
                })?;
                out.extend_from_slice(&y.to_le_bytes());
            }
            Ok(Self::from_bytes(out, ArrayDtype::U16).into_ref(&vm.ctx))
        }

        /// to_u32() -> Array[u32]：放宽。
        #[pymethod]
        fn to_u32(&self, vm: &VirtualMachine) -> PyResult<PyRef<Self>> {
            let mut out: Vec<u8> = Vec::with_capacity(self.count * 4);
            for i in 0..self.count {
                let x = self.elem(i) as i64;
                let y = u32::try_from(x)
                    .map_err(|_| vm.new_value_error(format!("第 {i} 个元素 {x} 超出 u32")))?;
                out.extend_from_slice(&y.to_le_bytes());
            }
            Ok(Self::from_bytes(out, ArrayDtype::U32).into_ref(&vm.ctx))
        }
    }

    /// 绑定组（access.bind_group 产物；透明句柄）
    #[derive(PyPayload)]
    #[pyattr]
    #[pyclass(module = "pygame.render", name = "BindGroup", unhashable = true)]
    pub(crate) struct PyBindGroup {
        inner: sf::BindGroup,
    }

    impl PyBindGroup {
        /// 唯一标识（inner 地址——with 块生命周期内稳定）
        pub(crate) fn inner_ptr(&self) -> usize {
            std::ptr::from_ref(&self.inner) as usize
        }
    }

    #[pyclass]
    impl PyBindGroup {}

    /// 渲染管线（access.pipeline 产物；透明句柄）
    #[derive(PyPayload)]
    #[pyattr]
    #[pyclass(module = "pygame.render", name = "Pipeline", unhashable = true)]
    pub(crate) struct PyPipeline {
        inner: Arc<sf::RenderPipeline>,
    }

    #[pyclass]
    impl PyPipeline {}

    /// 计算管线（access.compute_pipeline 产物；透明句柄）
    #[derive(PyPayload)]
    #[pyattr]
    #[pyclass(module = "pygame.render", name = "ComputePipeline", unhashable = true)]
    pub(crate) struct PyComputePipeline {
        inner: Arc<sf::ComputePipeline>,
    }

    #[pyclass]
    impl PyComputePipeline {}

    /// 采样器（access.sampler 产物；透明句柄）
    #[derive(PyPayload)]
    #[pyattr]
    #[pyclass(module = "pygame.render", name = "Sampler", unhashable = true)]
    pub(crate) struct PySampler {
        inner: Arc<wgpu::Sampler>,
    }

    #[pyclass]
    impl PySampler {}

    /// GPU 纹理（access.texture 产物；透明句柄——sampled 采样 /
    /// bind_group "texture" 绑定同口）
    #[derive(PyPayload)]
    #[pyattr]
    #[pyclass(module = "pygame.render", name = "Texture", unhashable = true)]
    pub(crate) struct PyTexture {
        texture: Arc<sf::RenderTexture>,
    }

    #[pyclass]
    impl PyTexture {
        /// size() -> (int, int)（像素）
        #[pymethod]
        fn size(&self) -> (u32, u32) {
            (self.texture.width(), self.texture.height())
        }

        /// format() -> str：纹理格式（Debug 名——"Rgba8Unorm"/"Rgba32Float"
        /// 等；sampled/rgba32f/数据纹理格式查询——2026-11-16 类型补齐）。
        #[pymethod]
        fn format(&self) -> String {
            format!("{:?}", self.texture.format())
        }

        /// 默认采样视图（2D 全 mip；缓存于纹理内部）
        pub(crate) fn default_view(&self) -> Arc<wgpu::TextureView> {
            use sf::RenderTextureViewKey;
            self.texture.get_view(&RenderTextureViewKey {
                base_mip: 0,
                mip_count: 1,
                base_layer: 0,
                layer_count: None,
                dimension: wgpu::TextureViewDimension::D2,
                aspect: wgpu::TextureAspect::All,
            })
        }
    }

    // ── 主屏查询（两入口之二——attachment/格式/尺寸经 RenderSurface）──

    /// 主屏当前帧颜色附件（快照副本；查询/未来自绘逃生口——不透明句柄）
    #[derive(PyPayload)]
    #[pyattr]
    #[pyclass(module = "pygame.render", name = "ColorAttachment", unhashable = true)]
    pub(crate) struct PyColorAttachment;

    #[pyclass]
    impl PyColorAttachment {}

    /// screen_attachment() -> ColorAttachment | None（当前帧颜色附件；
    /// 须在帧内（with 会话中）调用——present 后失效）
    #[pyfunction]
    fn screen_attachment(vm: &VirtualMachine) -> PyResult<Option<PyRef<PyColorAttachment>>> {
        let screen = starfish_pygame::display::get_screen();
        let got = screen.with_surface(|s| s.get_current_color_attachment()).is_some();
        Ok(if got {
            Some(PyColorAttachment.into_ref(&vm.ctx))
        } else {
            None
        })
    }

    /// screen_format() -> str（主屏颜色格式名——wgpu 枚举字符串形态，
    /// 非危险对象）
    #[pyfunction]
    fn screen_format() -> String {
        format!("{:?}", starfish_pygame::display::get_screen().color_format())
    }

    /// screen_size() -> (w, h)（物理像素）
    #[pyfunction]
    fn screen_size() -> (u32, u32) {
        sf::DrawTarget::size(starfish_pygame::display::get_screen())
    }

    /// screen_samples() -> int（MSAA 样本数）
    #[pyfunction]
    fn screen_samples() -> u32 {
        starfish_pygame::display::get_screen().sample_count()
    }

    /// write_camera_mvp(buf[, cam_mvp])：矩阵（列主 16 float）写入
    /// Buffer——**自绘管线在设置相机处的引擎侧 letterbox 插入点**
    ///（group0/b0 = 64B mat4 定约）。两形态：
    /// · 单参 = present_fit × ndc_mvp（NDC 恒等域，域分层 v4——
    ///   Screen 无会话相机，2026-12-03 状态机退役）；
    /// · 双参 = 自管相机矩阵（如 game_camera_* 的 .mvp()）
    ///   ——引擎自动左乘呈现拟合收进画布（脚本零矩阵知识；桌面/全屏
    ///   恒等，Android 窗口化与主绘制/UI/物理调试线同一映射）。
    #[pyfunction]
    fn write_camera_mvp(
        buf: PyRef<PyBuffer>,
        cam_mvp: rustpython_vm::function::OptionalOption<PyRef<PyMat4>>,
    ) {
        // OptionalOption 坑族根修（2026-11-24）——缺省/None/值三态统一
        let screen = starfish_pygame::display::get_screen();
        let m = match cam_mvp.flatten() {
            Some(cm) => {
                let fit = screen.present_fit();
                fit * cm.0.get()
            }
            // 单参形态（两段式统一 2026-11-18）：Shcreen 无会话相机
            // （2026-12-03 状态机退役）→ NDC 恒等 × present_fit = 纯
            // letterbox 单段，与主绘制同一呈现映射
            _ => screen.present_fit() * starfish_pygame::camera::Camera::ndc_mvp(),
        };
        let bytes: Vec<u8> = m
            .to_cols_array()
            .iter()
            .flat_map(|f| f.to_le_bytes())
            .collect();
        if let Some(gpu) = sf::gpu_info() {
            gpu.raw_queue().write_buffer(&buf.inner, 0, &bytes);
        }
    }

    /// screen_frame_state() -> str：帧生命周期状态（诊断——begun/
    /// color_frame/物理尺寸，定位探针时序与跳帧）
    #[pyfunction]
    fn screen_frame_state() -> String {
        starfish_pygame::display::get_screen().frame_state()
    }

    /// set_fb_dump(on)：帧缓冲取证 dump 开关（诊断——present 内 resolve
    /// 后采样帧缓冲，经 console_log 落 [fb-dump] 行；Android = dev_log）
    #[pyfunction]
    fn set_fb_dump(on: bool) {
        starfish_render::render_surface::set_fb_dump(on);
    }

    /// screen_probe() -> [(x, y, r, g, b, a), ...]：帧缓冲网格回读
    /// （诊断专用；**flip 前调用有效**——读当前交换链真实内容，绕过
    /// 截图/合成器）。同时经 console_log 落 [screen-probe] 行
    ///（Android = dev_log.txt 可取证）。
    #[pyfunction]
    fn screen_probe(vm: &VirtualMachine) -> PyResult<PyObjectRef> {
        let samples = starfish_pygame::display::get_screen().readback_probe();
        let fmt: Vec<String> = samples
            .iter()
            .map(|(x, y, c)| format!("({x},{y})=#{:02X}{:02X}{:02X}", c[0], c[1], c[2]))
            .collect();
        starfish_debug::log_debug!(&format!("[screen-probe] {}", fmt.join(" ")));
        let items: Vec<PyObjectRef> = samples
            .iter()
            .map(|(x, y, c)| {
                vm.ctx
                    .new_tuple(vec![
                        vm.ctx.new_int(*x as i64).into(),
                        vm.ctx.new_int(*y as i64).into(),
                        vm.ctx.new_int(c[0] as i64).into(),
                        vm.ctx.new_int(c[1] as i64).into(),
                        vm.ctx.new_int(c[2] as i64).into(),
                        vm.ctx.new_int(c[3] as i64).into(),
                    ])
                    .into()
            })
            .collect();
        Ok(vm.ctx.new_list(items).into())
    }

    // ══════════════════════════════════════════════════════════════
    // 批次 D：raw_render 直绘会话（命令记录 → 提交时点回放）
    // ══════════════════════════════════════════════════════════════

    /// 直绘命令（记录-回放：pass 借用无法跨 Python 持有）
    enum RawCmd {
        Pipeline(PyRef<PyPipeline>),
        BindGroup(u32, PyRef<PyBindGroup>),
        Mesh(PyRef<PyMesh>),
        Draw(u32, u32),
        /// 实例化绘制（instances 段——GPU 粒子 instanced 通路，2026-11-16 补齐）
        DrawInstances(u32, u32, u32),
        DrawIndexed(u32, u32),
        /// 索引实例化绘制（instances + base_vertex——蒙皮/批量形态）
        DrawIndexedInstances(u32, u32, u32, i32),
        /// 全量绘制（set_mesh + 按自身计数——免手填顶点范围）
        DrawMesh(PyRef<PyMesh>),
        /// 全量实例化绘制（draw_mesh_instanced——mesh 自身计数 + 实例数）
        DrawMeshInstanced(PyRef<PyMesh>, u32),
        Scissor(u32, u32, u32, u32),
        Viewport(f32, f32, f32, f32, f32, f32),
        /// 模板动态状态（管线开 stencil 面时）
        StencilRef(u32),
        /// 混合动态常量（blend 用 Constant 因子时）
        BlendConstant(f64, f64, f64, f64),
        /// 调试标注（RenderDoc/Nsight 捕获时可见）
        PushDebugGroup(String),
        PopDebugGroup,
        DebugMarker(String),
        /// indirect 绘制（范围参数在 buffer 内：u32 序列）
        DrawIndirect(PyRef<PyBuffer>, u64),
        DrawIndexedIndirect(PyRef<PyBuffer>, u64),
    }

    /// raw_render 直绘会话（`with t.raw_render(depth=False) as p:`
    /// ——与 `with render()` 并列的底层入口）：p 的方法**记录命令**，
    /// __exit__ 排程到目标提交时点（Screen=present 全部批之后 /
    /// Surface=flush 之后）经 OverlayCtx 回放——恒在游戏内容之上；
    /// 深度恒清 1.0（客人叠加定约）。管线深度须与 depth 参数配对。
    /// **严格精细控制定约（2026-10-25 用户定夺）**：引擎不做相机兜底
    /// ——相机 buffer 由用户全权管理（会话内 `write_camera_mvp(buf)`
    /// 即时写；同帧多 raw 会话须各持独立 buf，共享同一 buf 会被
    /// 后写覆盖[回放延迟性]）。
    #[derive(PyPayload)]
    #[pyattr]
    #[pyclass(module = "pygame.render", name = "RawPass", unhashable = true)]
    pub(crate) struct PyRawPass {
        cmds: std::cell::RefCell<Vec<RawCmd>>,
        depth: bool,
        /// None = 主屏（present 收口）；Some = 离屏面（flush 收口）
        surface: Option<std::sync::Arc<sf::Surface>>,
        /// 1.4 管线缓存：录制层状态去重——同管线/同 bind group 跳过
        /// 冗余 set 命令（Arc 指针作 ID，with 块生命周期内稳定）
        st_pipe: std::cell::Cell<usize>,
        st_binds: std::cell::RefCell<std::collections::HashMap<u32, usize>>,
    }

    #[pyclass]
    impl PyRawPass {
        #[pymethod]
        fn __enter__(zelf: PyRef<Self>) -> PyRef<Self> {
            zelf
        }

        /// 会话收口：命令排程到目标提交时点回放（登记序即执行序；
        /// 恒在游戏内容之上——客人叠加定约，深度恒清 1.0）
        #[pymethod]
        fn __exit__(&self, _exc: rustpython_vm::function::FuncArgs, vm: &VirtualMachine) -> bool {
            let cmds = std::mem::take(&mut *self.cmds.borrow_mut());
            let depth = self.depth;
            let replay = move |octx: &mut sf::OverlayCtx| {
                octx.with_pass("raw_render", depth, |pass| {
                    for c in &cmds {
                        match c {
                            RawCmd::Pipeline(p) => pass.set_pipeline(&p.inner),
                            RawCmd::BindGroup(i, g) => pass.set_bind_group(*i, &g.inner),
                            RawCmd::Mesh(m) => pass.set_mesh(&m.inner),
                            RawCmd::Draw(a, b) => pass.draw(*a..*b, 0..1),
                            RawCmd::DrawInstances(a, b, i) => {
                                pass.draw(*a..*b, 0..*i)
                            }
                            RawCmd::DrawIndexedInstances(a, b, i, bv) => {
                                pass.draw_indexed(*a..*b, *bv, 0..*i)
                            }
                            RawCmd::DrawIndexed(a, b) => {
                                pass.draw_indexed(*a..*b, 0, 0..1)
                            }
                            RawCmd::DrawMesh(m) => pass.draw_mesh(&m.inner),
                            RawCmd::DrawMeshInstanced(m, i) => {
                                pass.draw_mesh_instanced(&m.inner, 0..*i)
                            }
                            RawCmd::Scissor(x, y, w, h) => {
                                pass.set_scissor_rect(*x, *y, *w, *h)
                            }
                            RawCmd::Viewport(x, y, w, h, n, f) => {
                                pass.set_viewport(*x, *y, *w, *h, *n, *f)
                            }
                            RawCmd::StencilRef(v) => pass.set_stencil_reference(*v),
                            RawCmd::BlendConstant(r, g, b, a) => {
                                pass.set_blend_constant(wgpu::Color {
                                    r: *r,
                                    g: *g,
                                    b: *b,
                                    a: *a,
                                })
                            }
                            RawCmd::PushDebugGroup(l) => pass.push_debug_group(l),
                            RawCmd::PopDebugGroup => pass.pop_debug_group(),
                            RawCmd::DebugMarker(l) => pass.insert_debug_marker(l),
                            RawCmd::DrawIndirect(buf, off) => {
                                pass.draw_indirect(&buf.inner, *off)
                            }
                            RawCmd::DrawIndexedIndirect(buf, off) => {
                                pass.draw_indexed_indirect(&buf.inner, *off)
                            }
                        }
                    }
                });
            };
            match &self.surface {
                None => {
                    let _ = starfish_pygame::render::session::with_screen(|pass| {
                        pass.defer_overlay(Box::new(replay))
                    });
                }
                Some(surf) => surf.defer_overlay(replay),
            }
            let _ = vm;
            false
        }

        /// set_pipeline(pipeline)——1.4 管线缓存：同管线跳过冗余命令
        #[pymethod]
        fn set_pipeline(&self, pipeline: PyRef<PyPipeline>) {
            let id = std::sync::Arc::as_ptr(&pipeline.inner) as usize;
            if self.st_pipe.get() == id {
                return;
            }
            self.st_pipe.set(id);
            self.st_binds.borrow_mut().clear(); // 管线变更 = bind 语义重置
            self.cmds.borrow_mut().push(RawCmd::Pipeline(pipeline));
        }

        /// set_bind_group(index, group)——同槽位同组跳过冗余命令
        #[pymethod]
        fn set_bind_group(&self, index: u32, group: PyRef<PyBindGroup>) {
            let id = group.inner_ptr();
            if self.st_binds.borrow().get(&index) == Some(&id) {
                return;
            }
            self.st_binds.borrow_mut().insert(index, id);
            self.cmds.borrow_mut().push(RawCmd::BindGroup(index, group));
        }

        /// set_mesh(mesh)（顶点 + 索引一并绑定）
        #[pymethod]
        fn set_mesh(&self, mesh: PyRef<PyMesh>) {
            self.cmds.borrow_mut().push(RawCmd::Mesh(mesh));
        }

        /// draw(first, end)：顶点范围绘制
        #[pymethod]
        fn draw(&self, first: u32, end: u32) {
            self.cmds.borrow_mut().push(RawCmd::Draw(first, end));
        }

        /// draw_indexed(first, end)：索引范围绘制（须 set_mesh 有索引）
        #[pymethod]
        fn draw_indexed(&self, first: u32, end: u32) {
            self.cmds.borrow_mut().push(RawCmd::DrawIndexed(first, end));
        }

        /// set_scissor(x, y, w, h)（像素裁剪）
        #[pymethod]
        fn set_scissor(&self, x: u32, y: u32, w: u32, h: u32) {
            self.cmds.borrow_mut().push(RawCmd::Scissor(x, y, w, h));
        }

        /// set_viewport(x, y, w, h, min_depth, max_depth)
        #[pymethod]
        fn set_viewport(&self, x: f32, y: f32, w: f32, h: f32, min_d: f32, max_d: f32) {
            self.cmds
                .borrow_mut()
                .push(RawCmd::Viewport(x, y, w, h, min_d, max_d));
        }

        /// draw_mesh(mesh)：全量绘制（自动 set_mesh + 按自身顶点/索引
        /// 计数——免手填范围；set_mesh+draw 的便利形态）
        #[pymethod]
        fn draw_mesh(&self, mesh: PyRef<PyMesh>) {
            self.cmds.borrow_mut().push(RawCmd::DrawMesh(mesh));
        }


        /// draw_mesh_instanced(mesh, instances)：全量**实例化**绘制
        /// （GPU 粒子 instanced 通路——mesh 自身计数 × 实例数；
        /// copy_mesh_vertices 供数的最后一环，2026-11-16 补齐）。
        #[pymethod]
        fn draw_mesh_instanced(&self, mesh: PyRef<PyMesh>, instances: u32) {
            self.cmds
                .borrow_mut()
                .push(RawCmd::DrawMeshInstanced(mesh, instances));
        }

        /// draw_instances(first, end, instances)：顶点范围实例化绘制。
        #[pymethod]
        fn draw_instances(&self, first: u32, end: u32, instances: u32) {
            self.cmds
                .borrow_mut()
                .push(RawCmd::DrawInstances(first, end, instances));
        }

        /// draw_indexed_instances(first, end, instances, base_vertex)：
        /// 索引范围实例化绘制（base_vertex 显式传 0 = 不偏移）。
        #[pymethod]
        fn draw_indexed_instances(
            &self,
            first: u32,
            end: u32,
            instances: u32,
            base_vertex: i32,
        ) {
            self.cmds.borrow_mut().push(RawCmd::DrawIndexedInstances(
                first,
                end,
                instances,
                base_vertex,
            ));
        }
        /// set_stencil_reference(value)：模板动态参考值（管线开
        /// stencil 面时的 per-draw 动态状态）
        #[pymethod]
        fn set_stencil_reference(&self, value: u32) {
            self.cmds.borrow_mut().push(RawCmd::StencilRef(value));
        }

        /// set_blend_constant(r, g, b, a)：混合动态常量（blend 因子
        /// 用 Constant/OneMinusConstant 时）
        #[pymethod]
        fn set_blend_constant(&self, r: f64, g: f64, b: f64, a: f64) {
            self.cmds
                .borrow_mut()
                .push(RawCmd::BlendConstant(r, g, b, a));
        }

        /// push_debug_group(label)：调试组开（RenderDoc/Nsight 捕获
        /// 时的命令分组标注）
        #[pymethod]
        fn push_debug_group(&self, label: String) {
            self.cmds.borrow_mut().push(RawCmd::PushDebugGroup(label));
        }

        /// pop_debug_group()：调试组闭
        #[pymethod]
        fn pop_debug_group(&self) {
            self.cmds.borrow_mut().push(RawCmd::PopDebugGroup);
        }

        /// insert_debug_marker(label)：单点调试标注
        #[pymethod]
        fn insert_debug_marker(&self, label: String) {
            self.cmds.borrow_mut().push(RawCmd::DebugMarker(label));
        }

        /// draw_indirect(buf, offset)：间接绘制——顶点/实例范围在
        /// buffer 内（u32×4：vertex_count, instance_count, first_vertex,
        /// first_instance；buffer 须 usage="indirect" 创建 + u32 写入）
        #[pymethod]
        fn draw_indirect(&self, buf: PyRef<PyBuffer>, offset: u64) {
            self.cmds
                .borrow_mut()
                .push(RawCmd::DrawIndirect(buf, offset));
        }

        /// draw_indexed_indirect(buf, offset)：索引间接绘制（u32×5：
        /// index_count, instance_count, first_index, base_vertex,
        /// first_instance）
        #[pymethod]
        fn draw_indexed_indirect(&self, buf: PyRef<PyBuffer>, offset: u64) {
            self.cmds
                .borrow_mut()
                .push(RawCmd::DrawIndexedIndirect(buf, offset));
        }
    }

    /// raw_render(depth=False, surface=None) -> RawPass：直绘会话入口
    ///（PyScreenSession/PySurfaceSession 的 raw_render 委托到此；主屏
    /// 版须在 with screen.render() 块内——排程经活跃会话，Surface 版
    /// 经面 flush 收口）
    pub(crate) fn raw_pass(
        depth: bool,
        surface: Option<std::sync::Arc<sf::Surface>>,
        vm: &VirtualMachine,
    ) -> PyResult<PyRef<PyRawPass>> {
        if surface.is_none() {
            starfish_pygame::render::session::with_screen(|_| {}).map_err(|_| {
                vm.new_type_error(
                    "raw_render 须在 `with screen.render():` 会话块内调用（p = t.raw_render()）",
                )
            })?;
        }
        Ok(PyRawPass {
            cmds: std::cell::RefCell::new(Vec::new()),
            depth,
            surface,
            st_pipe: std::cell::Cell::new(0),
            st_binds: std::cell::RefCell::new(std::collections::HashMap::new()),
        }
        .into_ref(&vm.ctx))
    }

    // ── raw_compute 计算会话（compute 绑定收官）──────────────────────

    /// 计算命令（记录-回放；独立 compute pass——无附件，资源经 bind
    /// group 访问）
    enum ComputeCmd {
        Pipeline(PyRef<PyComputePipeline>),
        BindGroup(u32, PyRef<PyBindGroup>),
        Dispatch(u32, u32, u32),
        /// compute 写 storage → copy 到 uniform 的 GPU 闭环命令
        CopyBuffer(PyRef<PyBuffer>, PyRef<PyBuffer>, u64),
        /// compute 写 storage → 搬进采样纹理（大 N 数据通路——VS
        /// texelFetch；bpr 256 对齐，(w,h) = 拷贝区域）
        CopyBufferToTexture(PyRef<PyBuffer>, PyRef<PyTexture>, u32, u32, u32),
        /// storage → mesh 顶点缓冲（instanced 粒子——顶点属性通路）
        CopyMeshVertices(PyRef<PyMesh>, PyRef<PyBuffer>, u64),
        /// storage → mesh 索引缓冲（动态索引通路——粒子重生序/实例筛选
        /// GPU 侧维护；无索引 mesh = 回放期跳过 + 告警）
        CopyMeshIndices(PyRef<PyMesh>, PyRef<PyBuffer>, u64),
    }

    /// raw_compute 计算会话（`with t.raw_compute() as p:`——p 记录
    /// set_pipeline/set_bind_group/dispatch，__exit__ 排程到 present 收口
    /// 回放（独立 compute pass，恒在渲染内容之后提交）。同帧多会话各持
    /// 命令，按登记序执行。
    #[derive(PyPayload)]
    #[pyattr]
    #[pyclass(module = "pygame.render", name = "RawCompute", unhashable = true)]
    pub(crate) struct PyRawCompute {
        cmds: std::cell::RefCell<Vec<ComputeCmd>>,
    }

    #[pyclass]
    impl PyRawCompute {
        #[pymethod]
        fn __enter__(zelf: PyRef<Self>) -> PyRef<Self> {
            zelf
        }

        /// 会话收口：排程到 present 收口（独立 compute pass 回放）
        #[pymethod]
        fn __exit__(&self, _exc: rustpython_vm::function::FuncArgs, vm: &VirtualMachine) -> bool {
            let cmds = std::mem::take(&mut *self.cmds.borrow_mut());
            // 分离：compute pass 内命令 / pass 后的缓冲拷贝（copy 走
            // encoder、不在 pass 内——拷贝源是本 pass 的写入结果）
            let (compute_cmds, copies): (Vec<_>, Vec<_>) = cmds
                .into_iter()
                .partition(|c| {
                    !matches!(
                        c,
                        ComputeCmd::CopyBuffer(_, _, _)
                            | ComputeCmd::CopyBufferToTexture(..)
                            | ComputeCmd::CopyMeshVertices(..)
                            | ComputeCmd::CopyMeshIndices(..)
                    )
                });
            let replay = move |octx: &mut sf::OverlayCtx| {
                octx.with_compute_pass("raw_compute", |cp| {
                    for c in &compute_cmds {
                        match c {
                            ComputeCmd::Pipeline(p) => cp.set_pipeline(&p.inner),
                            // bind 组位按登记序自动排（引擎 compute pass
                            // 定约——set_pipeline 后从 0 递增）
                            ComputeCmd::BindGroup(_i, g) => cp.set_bind_group(&g.inner),
                            ComputeCmd::Dispatch(x, y, z) => cp.dispatch(*x, *y, *z),
                            _ => {}
                        }
                    }
                });
                for c in &copies {
                    if let ComputeCmd::CopyBuffer(src, dst, size) = c {
                        octx.copy_buffer_to_buffer(&src.inner, &dst.inner, *size);
                    }
                }
                for c in &copies {
                    if let ComputeCmd::CopyBufferToTexture(src, tex, bpr, w, h) = c {
                        octx.copy_buffer_to_texture(
                            &src.inner,
                            *bpr,
                            &tex.texture.inner(),
                            *w,
                            *h,
                        );
                    }
                }
                for c in &copies {
                    if let ComputeCmd::CopyMeshVertices(mesh, src, size) = c {
                        // 尺寸守卫：超目标容量 = 截断 + 告警（wasm 上校验
                        // 错误会 trap——源头拦住，符合"永不崩溃"定约）
                        let cap = mesh.inner.vertex_buffer().size();
                        let n = if *size > cap {
                            starfish_debug::log_warn!(format!(
                                "[copy_mesh_vertices] 拷贝 {size}B 超顶点缓冲 {cap}B——截断"
                            ));
                            cap
                        } else {
                            *size
                        };
                        octx.copy_buffer_to_buffer(&src.inner, mesh.inner.vertex_buffer(), n);
                    }
                }
                for c in &copies {
                    if let ComputeCmd::CopyMeshIndices(mesh, src, size) = c {
                        // 守卫同顶点口 + 无索引 mesh = 跳过 + 告警（index
                        // 缓冲只能建时建立——builder indices/index_bytes）
                        let Some(ib) = mesh.inner.index_buffer() else {
                            starfish_debug::log_warn!(
                                "[copy_mesh_indices] mesh 无索引缓冲——跳过（建时未给 indices/index_bytes）"
                            );
                            continue;
                        };
                        let cap = ib.size();
                        let n = if *size > cap {
                            starfish_debug::log_warn!(format!(
                                "[copy_mesh_indices] 拷贝 {size}B 超索引缓冲 {cap}B——截断"
                            ));
                            cap
                        } else {
                            *size
                        };
                        octx.copy_buffer_to_buffer(&src.inner, ib, n);
                    }
                }
            };
            let _ = starfish_pygame::render::session::with_screen(|pass| {
                pass.defer_overlay(Box::new(replay))
            });
            let _ = vm;
            false
        }

        /// set_pipeline(pipeline)
        #[pymethod]
        fn set_pipeline(&self, pipeline: PyRef<PyComputePipeline>) {
            self.cmds.borrow_mut().push(ComputeCmd::Pipeline(pipeline));
        }

        /// set_bind_group(index, group)
        #[pymethod]
        fn set_bind_group(&self, index: u32, group: PyRef<PyBindGroup>) {
            self.cmds.borrow_mut().push(ComputeCmd::BindGroup(index, group));
        }

        /// dispatch(x, y=1, z=1)：工作组派发。**OptionalArg 根修**
        ///（2026-11-24 挂账①取证：Option 直型在 pymethod 里不可省略
        /// ——dispatch(8, 8) 两参即 TypeError"expected 3 arguments"，
        /// "引擎丢 y 维"实为此 TypeError 的误判归因；Option 可选须
        /// OptionalArg 形态——绑定层五定约正条）
        #[pymethod]
        fn dispatch(
            &self,
            x: u32,
            y: rustpython_vm::function::OptionalOption<u32>,
            z: rustpython_vm::function::OptionalOption<u32>,
        ) {
            // OptionalOption 坑族根修（2026-11-24）——缺省/None/值三态统一
            let y = y.flatten().unwrap_or(1);
            let z = z.flatten().unwrap_or(1);
            self.cmds.borrow_mut().push(ComputeCmd::Dispatch(x, y, z));
        }

        /// copy_buffer(src, dst, size)：compute 写 storage → copy 到
        /// uniform 的 GPU 闭环命令（render 端读 uniform——顶点段 SSBO
        /// 设备相关的规避路径）。size 字节。
        #[pymethod]
        fn copy_buffer(&self, src: PyRef<PyBuffer>, dst: PyRef<PyBuffer>, size: u64) {
            self.cmds
                .borrow_mut()
                .push(ComputeCmd::CopyBuffer(src, dst, size));
        }

        /// copy_mesh_vertices(mesh, src, size)：storage → mesh 顶点缓冲
        /// 直搬（GPU 粒子 v3 instanced 通路——pos 平面即顶点属性数据）
        #[pymethod]
        fn copy_mesh_vertices(
            &self,
            mesh: PyRef<PyMesh>,
            src: PyRef<PyBuffer>,
            size: u64,
        ) {
            self.cmds.borrow_mut().push(ComputeCmd::CopyMeshVertices(
                mesh, src, size,
            ));
        }

        /// copy_mesh_indices(mesh, src, size)：storage → mesh 索引缓冲
        /// 直搬（动态索引通路——粒子重生序/实例筛选 GPU 侧维护）。⚠️
        /// 无索引 mesh（建时未给 indices/index_bytes）回放期跳过 + 告
        /// 警；超容量截断告警。
        #[pymethod]
        fn copy_mesh_indices(
            &self,
            mesh: PyRef<PyMesh>,
            src: PyRef<PyBuffer>,
            size: u64,
        ) {
            self.cmds.borrow_mut().push(ComputeCmd::CopyMeshIndices(
                mesh, src, size,
            ));
        }

        /// copy_buffer_to_texture(src, tex, bytes_per_row, w, h)：storage
        /// → 采样纹理（大 N 数据通路——texel.buffer 平面直搬；bpr 须
        /// 256 对齐，(w,h) = 拷贝区域）
        #[pymethod]
        fn copy_buffer_to_texture(
            &self,
            src: PyRef<PyBuffer>,
            tex: PyRef<PyTexture>,
            bytes_per_row: u32,
            w: u32,
            h: u32,
        ) {
            self.cmds.borrow_mut().push(ComputeCmd::CopyBufferToTexture(
                src, tex, bytes_per_row, w, h,
            ));
        }
    }

    /// raw_compute() -> RawCompute：计算会话入口（主屏版须在 with
    /// screen.render() 块内——排程经活跃会话，同 raw_render）
    pub(crate) fn raw_compute_session(
        vm: &VirtualMachine,
    ) -> PyResult<PyRef<PyRawCompute>> {
        starfish_pygame::render::session::with_screen(|_| {}).map_err(|_| {
            vm.new_type_error(
                "raw_compute 须在 `with screen.render():` 会话块内调用（p = t.raw_compute()）",
            )
        })?;
        Ok(PyRawCompute {
            cmds: std::cell::RefCell::new(Vec::new()),
        }
        .into_ref(&vm.ctx))
    }
    /// 遮挡探针（GPU 可见性判定口）：`screen.occlusion_probe(count)` 建。
    ///
    /// `test()` 提交本帧探测、`results()` 取上一次的结果——两件事刻意
    /// 分开：提交点必须紧跟场景 pack（深度承接），消费点通常在下一帧的
    /// 游戏逻辑里（决定画不画高模）。
    #[derive(PyPayload)]
    #[pyattr]
    #[pyclass(module = "pygame.render", name = "OcclusionProbe", unhashable = true)]
    pub(crate) struct PyOcclusionProbe {
        inner: sf::OcclusionProbe,
        screen_id: String,
    }

    impl PyOcclusionProbe {
        pub(crate) fn new(inner: sf::OcclusionProbe, screen_id: String) -> Self {
            Self { inner, screen_id }
        }
    }

    #[pyclass]
    impl PyOcclusionProbe {
        /// count() -> int：槽位容量（建时定死；test 传超出的条目被丢弃）
        #[pymethod]
        fn count(&self) -> u32 {
            self.inner.count()
        }

        /// test(items, camera=None) -> bool：提交本帧探测。
        /// `items` = `[(slot, VertexBuf, Mat4), ...]`——slot 由调用方给，
        /// results() 原样带回。返回 False = **没有提交**（本帧已提交过 /
        /// 帧未 pack），不是"全部被遮挡"。
        #[pymethod]
        fn test(
            &self,
            args: rustpython_vm::function::FuncArgs,
            vm: &VirtualMachine,
        ) -> PyResult<bool> {
            use crate::rpy::pygame::gfxdraw::gfxdraw::PyVertexBuf;
            use glam::Mat4;
            use rustpython_vm::builtins::PyTupleRef;

            let raw = args.args.first().ok_or_else(|| {
                vm.new_type_error(
                    "test(items, camera=None)：items = [(slot, VertexBuf, Mat4), ...]",
                )
            })?;
            let entries = raw
                .clone()
                .try_to_value::<Vec<PyObjectRef>>(vm)
                .map_err(|_| vm.new_type_error("test: items 须为序列"))?;
            let gpu = starfish_pygame::render::gpu_info()
                .ok_or_else(|| vm.new_runtime_error("遮挡探针须先 set_mode"))?;
            let mut items: Vec<(u32, Arc<starfish_gfx::VertexBuf>, Mat4)> =
                Vec::with_capacity(entries.len());
            for e in entries {
                let t: PyTupleRef = e
                    .downcast()
                    .map_err(|_| vm.new_type_error("test: 每项须为 (slot, VertexBuf, Mat4)"))?;
                let elems = t.as_slice();
                if elems.len() != 3 {
                    return Err(vm.new_type_error("test: 每项须为 (slot, VertexBuf, Mat4)"));
                }
                let slot: u32 = elems[0]
                    .clone()
                    .try_to_value(vm)
                    .map_err(|_| vm.new_type_error("test: slot 须为非负整数"))?;
                let buf = elems[1]
                    .clone()
                    .downcast::<PyVertexBuf>()
                    .map_err(|_| vm.new_type_error("test: 第二项须为 VertexBuf"))?;
                let model = elems[2]
                    .clone()
                    .downcast::<PyMat4>()
                    .map_err(|_| vm.new_type_error("test: 第三项须为 Mat4"))?;
                // 不烘 transform（模型矩阵走 MVP，不进顶点）
                let vbuf = (*buf).variant(&gpu.access, None, [1.0, 1.0, 1.0, 1.0]);
                items.push((slot, vbuf, model.0.get()));
            }
            let camera = args
                .kwargs
                .get("camera")
                .and_then(|o| o.clone().downcast::<PyGameCamera>().ok())
                .map(|c| c.0.get());
            let screen = starfish_pygame::display::get_screen_id(&self.screen_id);
            Ok(self.inner.test(screen, &items, camera.as_ref()))
        }

        /// results() -> list[(slot, visible)]：上一次提交的结果（首帧为
        /// 空列表）。Python 侧通常 `dict(probe.results())` 转成字典再查。
        #[pymethod]
        fn results(&self, vm: &VirtualMachine) -> PyObjectRef {
            let items: Vec<PyObjectRef> = self
                .inner
                .results()
                .into_iter()
                .map(|(slot, visible)| {
                    vm.ctx
                        .new_tuple(vec![
                            vm.ctx.new_int(slot).into(),
                            vm.ctx.new_bool(visible).into(),
                        ])
                        .into()
                })
                .collect();
            vm.ctx.new_list(items).into()
        }
    }

    pydbg!(PyOcclusionProbe, "OcclusionProbe(<slots>)");

    pydbg!(PyResourceAccess, "ResourceAccess(<gpu>)");
    pydbg!(PyShader, "Shader(<wgsl>)");
    pydbg!(PyBuffer, "Buffer(<raw>)");
    pydbg!(PyMesh, "Mesh(<gpu>)");
    pydbg!(PyBindGroup, "BindGroup(<gpu>)");
    pydbg!(PyPipeline, "Pipeline(<gpu>)");
    pydbg!(PyColorAttachment, "ColorAttachment(<frame>)");
    pydbg!(PyRawPass, "RawPass(<recording>)");
    pydbg!(PySampler, "Sampler(<gpu>)");
    pydbg!(PyTexture, "Texture(<gpu>)");
    pydbg!(PyComputePipeline, "ComputePipeline(<gpu>)");
    pydbg!(PyRawCompute, "RawCompute(<recording>)");
}

pub(crate) use render::module_def;
