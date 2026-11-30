//! pygame_modelparse —— 3D 模型解析绑定（独立顶层 Python 模块：
//! `import pygame_modelparse` 直达；pygame_spine/pygame_voxel 同范式）。
//!
//! 上游 = polysmelt crate（0.23，MIT-0 AND MIT，纯 Rust）——把 60+ 种
//! 模型格式读成**一份 glTF 2.0 Document**（JSON + buffer 字节），再
//! 按需吐 GLB、吐平面三角面（positions/normals/uvs/indices）。本模块
//! 只做接口与参数类型对接，不引上游源码：cargo 拉 crate，绑定层
//! 包装 Document/Read 面。
//!
//! 分工：本模块**只供数不渲染**——mesh() 的顶点/索引数组接
//! pygame.gfxdraw 的 VertexBuf 或 pygame.render 的 mesh 管线；
//! 骨骼动画播放走 pygame_ozz / pygame_spine，本模块只负责把模型
//! 文件读进来、转成引擎能吃的数组。
//!
//! 绑定面（对齐 pygame_spine 的"路径进对象出"）：
//! - load(path) / load_bytes(data, name) -> Model
//! - Model.source_info()/format()/triangles()/vertices()
//! - Model.mesh() -> dict{positions/normals/uvs/indices/prims}
//! - Model.glb() -> bytes、Model.save_glb(path) -> int（字节数）
//! - Model.json() -> str（glTF JSON 原文）

use rustpython_derive::{pymodule, pyclass};
use rustpython_vm::{PyPayload, PyRef, PyResult, VirtualMachine};

#[pymodule(name = "pygame_modelparse")]
pub mod pygame_modelparse {
    use super::*;
    use rustpython_vm::builtins::{PyBytesRef, PyStrRef};
    use rustpython_vm::PyObjectRef;

    use ::polysmelt::document::{Document, Pose};

    /// 已解析模型（Document 薄壳——JSON + buffer 字节已经全在内存）。
    #[derive(PyPayload)]
    #[pyattr]
    #[pyclass(module = "pygame_modelparse", name = "Model", unhashable = true)]
    pub(crate) struct PyModel {
        pub(crate) doc: Document,
    }

    impl std::fmt::Debug for PyModel {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str(&format!("Model(<{} tris>)", self.doc.triangles()))
        }
    }

    /// f32 流 → Python list[float]
    fn floats<'a>(vm: &VirtualMachine, it: impl Iterator<Item = &'a f32>) -> PyObjectRef {
        let v: Vec<PyObjectRef> = it.map(|x| vm.ctx.new_float(*x as f64).into()).collect();
        vm.ctx.new_list(v).into()
    }

    #[pyclass]
    impl PyModel {
        /// source_info() -> str：文件自述（单位/上轴/工具/时间等，
        /// 上游 SourceInfo 的 Debug 面——字段随格式变化，故走字符串）。
        #[pymethod]
        fn source_info(&self) -> String {
            format!("{:?}", self.doc.source_info())
        }

        /// format() -> str：识别出的源格式名（glTF / COLLADA / OBJ …）；
        /// 判不出时回 "unknown"。
        #[pymethod]
        fn format(&self) -> String {
            match self.doc.source_info().format {
                Some(f) => f.to_string(),
                None => "unknown".to_string(),
            }
        }

        /// triangles() -> int：默认场景的三角面数（只数 JSON，不解码）。
        #[pymethod]
        fn triangles(&self) -> i64 {
            self.doc.triangles() as i64
        }

        /// mesh() -> dict：默认场景**静态姿态**展平成一份三角面
        /// （节点变换/实例/morph/skin 全部烘进去）后的数组：
        /// positions/normals/uvs 为 f32 平铺、indices 为 u32 索引，
        /// 多 primitive 已按顶点基址重新编号并拼接。不绘制任何面时
        /// 抛 ValueError。
        #[pymethod]
        fn mesh(&self, vm: &VirtualMachine) -> PyResult<PyObjectRef> {
            let m = self
                .doc
                .flatten(Pose::Rest)
                .map_err(|e| vm.new_value_error(format!("展平失败: {e:?}")))?
                .ok_or_else(|| vm.new_value_error("该模型不绘制任何三角面（空场景？）"))?;

            let mut positions: Vec<f32> = Vec::new();
            let mut normals: Vec<f32> = Vec::new();
            let mut uvs: Vec<f32> = Vec::new();
            let mut indices: Vec<u32> = Vec::new();
            for p in &m.prims {
                let base = (positions.len() / 3) as u32;
                positions.extend(p.positions.iter().flat_map(|v| v.iter().copied()));
                if p.normals.len() == p.positions.len() {
                    normals.extend(p.normals.iter().flat_map(|v| v.iter().copied()));
                } else {
                    normals.extend(std::iter::repeat(0.0f32).take(p.positions.len() * 3));
                }
                if p.uvs.len() == p.positions.len() {
                    uvs.extend(p.uvs.iter().flat_map(|v| v.iter().copied()));
                } else {
                    uvs.extend(std::iter::repeat(0.0f32).take(p.positions.len() * 2));
                }
                indices.extend(p.indices.iter().map(|i| i + base));
            }

            let d = vm.ctx.new_dict();
            let set = |k: &str, v: PyObjectRef| {
                d.set_item(k, v, vm).map_err(|e| {
                    vm.new_runtime_error(format!("字典写入 {k} 失败: {e:?}"))
                })
            };
            set("positions", floats(vm, positions.iter()))?;
            set("normals", floats(vm, normals.iter()))?;
            set("uvs", floats(vm, uvs.iter()))?;
            set(
                "indices",
                vm.ctx
                    .new_list(
                        indices
                            .iter()
                            .map(|i| PyObjectRef::from(vm.ctx.new_int(*i as i64)))
                            .collect(),
                    )
                    .into(),
            )?;
            set("prims", vm.ctx.new_int(m.prims.len() as i64).into())?;
            set("vertices", vm.ctx.new_int((positions.len() / 3) as i64).into())?;
            Ok(d.into())
        }

        /// vertices() -> int：展平后的顶点数（含展平开销，一次算清）。
        #[pymethod]
        fn vertices(&self) -> i64 {
            self.doc
                .flatten(Pose::Rest)
                .ok()
                .flatten()
                .map(|m| m.prims.iter().map(|p| p.positions.len()).sum::<usize>() as i64)
                .unwrap_or(0)
        }

        /// glb() -> bytes：整份文档按 GLB 打包（buffer 全进二进制 chunk）。
        #[pymethod]
        fn glb(&self, vm: &VirtualMachine) -> PyResult<PyObjectRef> {
            let bytes = self
                .doc
                .to_glb()
                .map_err(|e| vm.new_value_error(format!("GLB 打包失败: {e:?}")))?;
            Ok(vm.ctx.new_bytes(bytes).into())
        }

        /// save_glb(path) -> int：GLB 落盘，返回字节数（对接管线/分发）。
        #[pymethod]
        fn save_glb(&self, path: PyStrRef, vm: &VirtualMachine) -> PyResult<i64> {
            let p = path
                .to_str()
                .ok_or_else(|| vm.new_value_error("路径含非 UTF-8 字符"))?;
            let f = std::fs::File::create(p)
                .map_err(|e| vm.new_value_error(format!("GLB 写入失败 {p}: {e}")))?;
            self.doc
                .write_glb(std::io::BufWriter::new(f))
                .map_err(|e| vm.new_value_error(format!("GLB 写入失败 {p}: {e:?}")))?;
            Ok(std::fs::metadata(p).map(|m| m.len() as i64).unwrap_or(0))
        }

        /// json() -> str：glTF 2.0 JSON 原文（buffer 无 uri——字节在
        /// 文档里）。要查材质/节点/动画细节时读这个。
        #[pymethod]
        fn json(&self, vm: &VirtualMachine) -> PyResult<String> {
            ::polysmelt::serde_json::to_string(self.doc.json())
                .map_err(|e| vm.new_value_error(format!("JSON 序列化失败: {e}")))
        }
    }

    // ── 模块函数 ─────────────────────────────────────────────────

    /// load(path) -> Model：按扩展名（或文件头）识别格式，模型引用的
    /// MTL 库/纹理/glTF buffer 按所在目录找（Folder 资产源）。
    #[pyfunction]
    fn load(path: PyStrRef, vm: &VirtualMachine) -> PyResult<PyRef<PyModel>> {
        let p = path
            .to_str()
            .ok_or_else(|| vm.new_value_error("路径含非 UTF-8 字符"))?;
        match ::polysmelt::open(p) {
            Ok(doc) => Ok(PyModel { doc }.into_ref(&vm.ctx)),
            Err(e) => Err(vm.new_value_error(format!("模型解析失败 {p}: {e:?}"))),
        }
    }

    /// load_bytes(data, name="") -> Model：内存解析——格式按 name 的
    /// 扩展名（大小写无关）或 data 文件头判断；name 可为空。
    /// 该形态不能引用外部文件（要引用就用 load 或 Loader 资产源）。
    #[pyfunction]
    fn load_bytes(
        data: PyBytesRef,
        name: PyStrRef,
        vm: &VirtualMachine,
    ) -> PyResult<PyRef<PyModel>> {
        let n = name.to_str().unwrap_or("");
        // 上游要 Bytes（'static 零拷贝容器）：拷一份 Vec 进去，Document 持有
        let bytes = data.as_bytes().to_vec();
        match ::polysmelt::read(bytes, n) {
            Ok(doc) => Ok(PyModel { doc }.into_ref(&vm.ctx)),
            Err(e) => Err(vm.new_value_error(format!("模型解析失败({n}): {e:?}"))),
        }
    }
}

// 宏展开的 module_def / 类型提到本层（registry 走本层路径）
pub(crate) use self::pygame_modelparse::{module_def, PyModel};

