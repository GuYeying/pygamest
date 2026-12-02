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
//! - Model.mesh(arrays=True, layout=None) -> dict{positions/normals/uvs/
//!   indices/prims/bones/bounds}（layout 给了再加 vertex_bytes/index_bytes）
//! - Model.glb() -> bytes、Model.save_glb(path) -> int（字节数）
//! - Model.json() -> str（glTF JSON 原文）

use rustpython_derive::{pymodule, pyclass, FromArgs};
use rustpython_vm::{PyPayload, PyRef, PyResult, VirtualMachine};

#[pymodule(name = "pygame_modelparse")]
pub mod pygame_modelparse {
    use super::*;
    use crate::rpy::pygame::render::render::ArrayDtype;
    use rustpython_vm::builtins::{PyBytesRef, PyStrRef};
    use rustpython_vm::PyObjectRef;

    use ::polysmelt::document::{Document, Pose};

    /// bake 收参（animation / fps 可省——缺省 -1 / 30.0）
    #[derive(FromArgs)]
    pub(crate) struct BakeArgs {
        #[pyarg(any, optional)]
        pub(crate) animation: Option<PyObjectRef>,
        #[pyarg(any, optional)]
        pub(crate) fps: Option<PyObjectRef>,
    }

    /// mesh 收参（layout 给了就顺带出 GPU 字节）
    #[derive(FromArgs)]
    pub(crate) struct MeshArgs {
        #[pyarg(any, optional)]
        pub(crate) layout: Option<PyObjectRef>,
    }

    /// layout 里的顶点属性语义
    #[derive(Clone, Copy)]
    enum Attr {
        Pos,
        Nrm,
        Uv,
        Col,
        Jnt,
        Wgt,
    }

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

    /// f32 切片 → Array 句柄：转字节进 Rc 就完事，不产生任何 PyFloat
    fn f32_array(vm: &VirtualMachine, v: &[f32]) -> PyObjectRef {
        let mut bytes: Vec<u8> = Vec::with_capacity(v.len() * 4);
        for x in v {
            bytes.extend_from_slice(&x.to_le_bytes());
        }
        let count = v.len();
        crate::rpy::pygame::render::render::PyArray {
            data: std::rc::Rc::new(bytes),
            off: 0,
            count,
            dtype: crate::rpy::pygame::render::render::ArrayDtype::F32,
        }
        .into_ref(&vm.ctx)
        .into()
    }

    /// u32 索引 → Array（dtype=U16 时按调用方判过的「顶点数 ≤65535」截断）
    fn index_array(
        vm: &VirtualMachine,
        v: &[u32],
        dtype: crate::rpy::pygame::render::render::ArrayDtype,
    ) -> PyObjectRef {
        let mut bytes: Vec<u8> = Vec::with_capacity(v.len() * dtype.size());
        for &i in v {
            match dtype {
                ArrayDtype::U16 => bytes.extend_from_slice(&(i as u16).to_le_bytes()),
                _ => bytes.extend_from_slice(&i.to_le_bytes()),
            }
        }
        let count = v.len();
        crate::rpy::pygame::render::render::PyArray {
            data: std::rc::Rc::new(bytes),
            off: 0,
            count,
            dtype,
        }
        .into_ref(&vm.ctx)
        .into()
    }

    /// 列主 16 元素矩阵相乘：返回 a·b
    fn mat4_mul(a: &[f32], b: &[f32]) -> [f32; 16] {
        let mut c = [0.0f32; 16];
        for col in 0..4 {
            for row in 0..4 {
                let mut s = 0.0f32;
                for k in 0..4 {
                    s += a[k * 4 + row] * b[col * 4 + k];
                }
                c[col * 4 + row] = s;
            }
        }
        c
    }

    /// 列主 16 元素仿射矩阵求逆（上 3×3 走伴随矩阵，末行按 [0,0,0,1]）
    fn mat4_inv_affine(m: &[f32]) -> [f32; 16] {
        let a = [[m[0], m[4], m[8]], [m[1], m[5], m[9]], [m[2], m[6], m[10]]];
        let det = a[0][0] * (a[1][1] * a[2][2] - a[1][2] * a[2][1])
            - a[0][1] * (a[1][0] * a[2][2] - a[1][2] * a[2][0])
            + a[0][2] * (a[1][0] * a[2][1] - a[1][1] * a[2][0]);
        let id = if det.abs() < 1e-12 { 0.0 } else { 1.0 / det };
        let mut r = [[0.0f32; 3]; 3];
        r[0][0] = (a[1][1] * a[2][2] - a[1][2] * a[2][1]) * id;
        r[0][1] = (a[0][2] * a[2][1] - a[0][1] * a[2][2]) * id;
        r[0][2] = (a[0][1] * a[1][2] - a[0][2] * a[1][1]) * id;
        r[1][0] = (a[1][2] * a[2][0] - a[1][0] * a[2][2]) * id;
        r[1][1] = (a[0][0] * a[2][2] - a[0][2] * a[2][0]) * id;
        r[1][2] = (a[0][2] * a[1][0] - a[0][0] * a[1][2]) * id;
        r[2][0] = (a[1][0] * a[2][1] - a[1][1] * a[2][0]) * id;
        r[2][1] = (a[0][1] * a[2][0] - a[0][0] * a[2][1]) * id;
        r[2][2] = (a[0][0] * a[1][1] - a[0][1] * a[1][0]) * id;
        let t = [m[12], m[13], m[14]];
        let mut o = [0.0f32; 16];
        for c in 0..3 {
            for row in 0..3 {
                o[c * 4 + row] = r[row][c];
            }
            o[12 + c] = -(r[c][0] * t[0] + r[c][1] * t[1] + r[c][2] * t[2]);
        }
        o[15] = 1.0;
        o
    }

    /// 列主矩阵 → (平移 3, 旋转 4, 缩放 3)：骨骼局部 TRS 的拆解。
    fn trs_of(m: glam::Mat4) -> [f32; 10] {
        let (s, r, t) = m.to_scale_rotation_translation();
        let q = r.to_array(); // [x, y, z, w]
        [t.x, t.y, t.z, q[0], q[1], q[2], q[3], s.x, s.y, s.z]
    }

    /// 展平姿态里的骨架 → Python 骨骼表。`Bone::matrix` 是世界变换，
    /// 这里换成**相对父骨的局部 TRS**（ozz 骨架要的就是这份）。
    fn bone_list(
        m: &::polysmelt::mesh::Mesh,
        vm: &VirtualMachine,
    ) -> PyResult<PyObjectRef> {
        let world: Vec<glam::Mat4> = m
            .skeleton
            .iter()
            .map(|b| glam::Mat4::from_cols_array(&b.matrix))
            .collect();
        let mut out: Vec<PyObjectRef> = Vec::with_capacity(m.skeleton.len());
        for (i, b) in m.skeleton.iter().enumerate() {
            let local = match b.parent.and_then(|p| world.get(p)) {
                Some(pw) => pw.inverse() * world[i],
                None => world[i],
            };
            let trs = trs_of(local);
            let d = vm.ctx.new_dict();
            let name = b.name.clone().unwrap_or_else(|| format!("bone{i}"));
            d.set_item("name", vm.ctx.new_str(name.as_str()).into(), vm)
                .map_err(|e| vm.new_runtime_error(format!("骨骼名写入失败: {e:?}")))?;
            d.set_item(
                "parent",
                vm.ctx.new_int(b.parent.map_or(-1, |p| p as i64)).into(),
                vm,
            )
            .map_err(|e| vm.new_runtime_error(format!("骨骼父索引写入失败: {e:?}")))?;
            d.set_item("node", vm.ctx.new_int(b.node as i64).into(), vm)
                .map_err(|e| vm.new_runtime_error(format!("骨骼节点写入失败: {e:?}")))?;
            for (k, sl) in [("t", &trs[0..3]), ("r", &trs[3..7]), ("s", &trs[7..10])] {
                d.set_item(k, floats(vm, sl.iter()), vm)
                    .map_err(|e| vm.new_runtime_error(format!("骨骼 {k} 写入失败: {e:?}")))?;
            }
            // 静止姿态的骨**世界**矩阵（列主 16 个）：逆绑定就是它的逆，
            // 校验蒙皮、自己补逆绑定都直接用它，别让调用方再乘一遍父子链。
            d.set_item(
                "world",
                floats(vm, world[i].to_cols_array().iter()),
                vm,
            )
            .map_err(|e| vm.new_runtime_error(format!("骨骼 world 写入失败: {e:?}")))?;
            out.push(d.into());
        }
        Ok(vm.ctx.new_list(out).into())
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

        /// mesh(layout=None) -> dict：默认场景**静态姿态**展平成一份三角面
        ///（节点变换/实例/morph/skin 全部烘进去）后的数据。多 primitive 已
        /// 按顶点基址重新编号并拼接；groups 给出每个 primitive 的索引区间与
        /// 材质号（分材质绘制用）。不绘制任何面时抛 ValueError。
        ///
        /// 六条属性是 `pygame.render.Array` 句柄而不是 list——positions /
        /// normals / uvs / colors / joints / weights 为 f32，indices 为 u16
        ///（>65535 顶点时 u32，看 dtype）。数据一直躺在 Rust 里，py 侧只有
        /// 一个句柄；要逐元素处理才 `arr.tolist()`，那一步才付 PyFloat 的代价。
        /// 六条是**分属性平铺**的，喂 GPU 请用下面的 layout 口（那里已经是
        /// 交错好的字节）；单属性网格也可以直接 `ac.mesh([...], vertices=arr)`。
        ///
        /// `layout=["position", ...]` 额外给 `vertex_bytes` / `index_bytes`
        /// 两条 bytes 列表（每分组一条，顺序同 groups；索引基址已减），直接喂
        /// `ac.mesh(layout, vertices_bytes=..., index_bytes=...)`——不走 Array，
        /// 也不产生任何逐元素对象。属性名可取 position(3) / normal(3) / uv(2) /
        /// color(3) / joints(4) / weights(4)，顺序即字节顺序。
        #[pymethod]
        fn mesh(&self, args: MeshArgs, vm: &VirtualMachine) -> PyResult<PyObjectRef> {
            let m = self
                .doc
                .flatten(Pose::Rest)
                .map_err(|e| vm.new_value_error(format!("展平失败: {e:?}")))?
                .ok_or_else(|| vm.new_value_error("该模型不绘制任何三角面（空场景？）"))?;

            let mut positions: Vec<f32> = Vec::new();
            let mut normals: Vec<f32> = Vec::new();
            let mut uvs: Vec<f32> = Vec::new();
            let mut colors: Vec<f32> = Vec::new();
            let mut indices: Vec<u32> = Vec::new();
            let mut joints: Vec<f32> = Vec::new();
            let mut weights: Vec<f32> = Vec::new();
            let mut groups: Vec<PyObjectRef> = Vec::new();
            // 每组几何区间记一份 Rust 侧的（vertex_start, vertex_count,
            // index_start, index_count），待会儿 layout 转字节直接用它
            let mut specs: Vec<(u32, usize, usize, usize)> = Vec::new();
            for p in &m.prims {
                let base = (positions.len() / 3) as u32;
                let idx_start = indices.len() as i64;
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
                // 顶点色只取 rgb（alpha 走材质 alpha）；源里没有就补 1（不影响乘法）
                if p.colors.len() == p.positions.len() {
                    for c in &p.colors {
                        colors.extend_from_slice(&c[..3]);
                    }
                } else {
                    colors.extend(std::iter::repeat(1.0f32).take(p.positions.len() * 3));
                }
                indices.extend(p.indices.iter().map(|i| i + base));

                // 蒙皮：每顶点 4 个关节号（进 skeleton 索引）+ 4 个权重
                if p.skin_joints.len() == p.positions.len() {
                    for j in &p.skin_joints {
                        for k in j {
                            joints.extend_from_slice(&[*k as f32]);
                        }
                    }
                    for w in p.renormalized_skin_weights() {
                        weights.extend_from_slice(&w);
                    }
                } else {
                    joints.extend(std::iter::repeat(0.0f32).take(p.positions.len() * 4));
                    weights.extend(std::iter::repeat(0.0f32).take(p.positions.len() * 4));
                }

                let g = vm.ctx.new_dict();
                let pairs: [(&str, PyObjectRef); 5] = [
                    ("material", vm.ctx.new_int(p.material as i64).into()),
                    ("index_start", vm.ctx.new_int(idx_start).into()),
                    ("index_count", vm.ctx.new_int(p.indices.len() as i64).into()),
                    ("vertex_start", vm.ctx.new_int(base as i64).into()),
                    ("vertex_count", vm.ctx.new_int(p.positions.len() as i64).into()),
                ];
                for (k, v) in pairs {
                    g.set_item(k, v, vm)
                        .map_err(|e| vm.new_runtime_error(format!("字典写入 {k} 失败: {e:?}")))?;
                }
                groups.push(g.into());
                specs.push((
                    base,
                    p.positions.len(),
                    idx_start as usize,
                    p.indices.len(),
                ));
            }

            let d = vm.ctx.new_dict();
            let set = |k: &str, v: PyObjectRef| {
                d.set_item(k, v, vm).map_err(|e| {
                    vm.new_runtime_error(format!("字典写入 {k} 失败: {e:?}"))
                })
            };
            // 包围盒 + 包围球：归一化/摆放本来就要，别让调用方再拿 Python 扫一遍
            let (mut lo, mut hi) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
            for p in positions.chunks_exact(3) {
                for k in 0..3 {
                    if p[k] < lo[k] {
                        lo[k] = p[k];
                    }
                    if p[k] > hi[k] {
                        hi[k] = p[k];
                    }
                }
            }
            if positions.is_empty() {
                lo = [0.0; 3];
                hi = [0.0; 3];
            }
            let ctr = [
                (lo[0] + hi[0]) * 0.5,
                (lo[1] + hi[1]) * 0.5,
                (lo[2] + hi[2]) * 0.5,
            ];
            let mut r2 = 0.0f32;
            for p in positions.chunks_exact(3) {
                let d = [p[0] - ctr[0], p[1] - ctr[1], p[2] - ctr[2]];
                let s = d[0] * d[0] + d[1] * d[1] + d[2] * d[2];
                if s > r2 {
                    r2 = s;
                }
            }
            let bounds = vm.ctx.new_dict();
            for (k, v) in [("min", lo), ("max", hi), ("center", ctr)] {
                bounds
                    .set_item(k, floats(vm, v.iter()), vm)
                    .map_err(|e| vm.new_runtime_error(format!("bounds.{k} 写入失败: {e:?}")))?;
            }
            bounds
                .set_item("radius", vm.ctx.new_float(r2.sqrt() as f64).into(), vm)
                .map_err(|e| vm.new_runtime_error(format!("bounds.radius 写入失败: {e:?}")))?;
            set("bounds", bounds.into())?;
            // 六条属性一律走 Array 句柄：数据本来就在这几个 Vec 里，转成字节
            // 塞进 Rc 就完事，不产生任何 PyFloat。要逐元素处理由调用方自己
            // tolist()——那是他的选择，不是每次载入都要交的税。
            set("positions", f32_array(vm, &positions))?;
            set("normals", f32_array(vm, &normals))?;
            set("uvs", f32_array(vm, &uvs))?;
            set("colors", f32_array(vm, &colors))?;
            let idx_dtype = if positions.len() / 3 > u16::MAX as usize {
                ArrayDtype::U32
            } else {
                ArrayDtype::U16
            };
            set("indices", index_array(vm, &indices, idx_dtype))?;
            set("joints", f32_array(vm, &joints))?;
            set("weights", f32_array(vm, &weights))?;
            // layout 给了就把 GPU 直喂的两条 bytes 也造出来：展平 / 合并
            // 都在上面做完了，这里只是按属性顺序重排一遍，不再碰文档。
            if let Some(obj) = &args.layout {
                let names: Vec<String> =
                    vm.extract_elements_with(obj, |x| x.str(vm).map(|s| s.to_string()))?;
                if names.is_empty() {
                    return Err(vm.new_value_error("layout 不可为空"));
                }
                let mut attrs: Vec<Attr> = Vec::with_capacity(names.len());
                let mut stride = 0usize;
                for name in &names {
                    let (a, sz) = match name.as_str() {
                        "position" => (Attr::Pos, 12usize),
                        "normal" => (Attr::Nrm, 12),
                        "uv" => (Attr::Uv, 8),
                        "color" => (Attr::Col, 12),
                        "joints" => (Attr::Jnt, 16),
                        "weights" => (Attr::Wgt, 16),
                        other => {
                            return Err(vm.new_value_error(format!(
                                "未知顶点属性 '{other}'（position/normal/uv/color/joints/weights）"
                            )))
                        }
                    };
                    stride += sz;
                    attrs.push(a);
                }
                let mut vbuf: Vec<PyObjectRef> = Vec::with_capacity(specs.len());
                let mut ibuf: Vec<PyObjectRef> = Vec::with_capacity(specs.len());
                for &(vstart, vcount, istart, icount) in &specs {
                    let vs = vstart as usize;
                    let mut buf: Vec<u8> = Vec::with_capacity(vcount * stride);
                    for v in vs..vs + vcount {
                        for a in &attrs {
                            match a {
                                Attr::Pos => {
                                    for k in 0..3 {
                                        buf.extend_from_slice(&positions[v * 3 + k].to_le_bytes());
                                    }
                                }
                                Attr::Nrm => {
                                    for k in 0..3 {
                                        buf.extend_from_slice(&normals[v * 3 + k].to_le_bytes());
                                    }
                                }
                                Attr::Uv => {
                                    for k in 0..2 {
                                        buf.extend_from_slice(&uvs[v * 2 + k].to_le_bytes());
                                    }
                                }
                                Attr::Col => {
                                    for k in 0..3 {
                                        buf.extend_from_slice(&colors[v * 3 + k].to_le_bytes());
                                    }
                                }
                                Attr::Jnt => {
                                    for k in 0..4 {
                                        buf.extend_from_slice(&joints[v * 4 + k].to_le_bytes());
                                    }
                                }
                                Attr::Wgt => {
                                    for k in 0..4 {
                                        buf.extend_from_slice(&weights[v * 4 + k].to_le_bytes());
                                    }
                                }
                            }
                        }
                    }
                    vbuf.push(vm.ctx.new_bytes(buf).into());

                    let mut ib: Vec<u8> = Vec::with_capacity(icount * 2);
                    for i in &indices[istart..istart + icount] {
                        let local = i
                            .checked_sub(vstart)
                            .filter(|x| *x <= u16::MAX as u32)
                            .ok_or_else(|| {
                                vm.new_value_error(format!(
                                    "分组顶点数超过 65535（索引 {i} 减基址 {vstart} 装不进 u16）——该分组要自己分块"
                                ))
                            })?;
                        ib.extend_from_slice(&(local as u16).to_le_bytes());
                    }
                    ibuf.push(vm.ctx.new_bytes(ib).into());
                }
                set("vertex_bytes", vm.ctx.new_list(vbuf).into())?;
                set("index_bytes", vm.ctx.new_list(ibuf).into())?;
            }
            set("prims", vm.ctx.new_int(m.prims.len() as i64).into())?;
            set("vertices", vm.ctx.new_int((positions.len() / 3) as i64).into())?;
            set("groups", vm.ctx.new_list(groups).into())?;
            set("materials", vm.ctx.new_int(m.materials.len() as i64).into())?;
            set("bones", bone_list(&m, vm)?)?;
            // 全骨逆绑定：顶点已经展平到场景空间，静止世界矩阵求逆就是能在
            // 绑定姿态下把骨矩阵压回单位阵的那一份。skins() 因为关节数和
            // 展平骨架对不上会被整副跳过，蒙皮着色器就靠这里的数据。
            let mut ibm: Vec<f32> = Vec::with_capacity(m.skeleton.len() * 16);
            for b in m.skeleton.iter() {
                ibm.extend_from_slice(
                    &glam::Mat4::from_cols_array(&b.matrix).inverse().to_cols_array(),
                );
            }
            set("inverse_bind", floats(vm, ibm.iter()))?;
            Ok(d.into())
        }


        /// skins() -> list[dict]：蒙皮表——joints（**骨骼号**，指向
        /// mesh()["bones"]，也就是顶点 JOINTS_0 的编号空间）+
        /// inverse_bind（平铺 16×n 列主逆绑定矩阵）+ bind_space（16 列主，
        /// 网格节点在静止姿态下的世界矩阵）。
        ///
        /// inverse_bind 已经右乘过 bind_space⁻¹：顶点是展平到场景空间的，
        /// 而 glTF 的逆绑定是网格节点局部空间的，两者差一个 bind_space。
        /// 这样一来 `骨矩阵 = 骨世界矩阵 × inverse_bind` 可以直接作用在
        /// mesh() 的 vertices 上，且绑定姿态下恒为单位阵。
        #[pymethod]
        fn skins(&self, vm: &VirtualMachine) -> PyResult<PyObjectRef> {
            let rig = self
                .doc
                .rig()
                .map_err(|e| vm.new_value_error(format!("读骨骼树失败: {e:?}")))?;
            let mesh = self
                .doc
                .flatten(Pose::Rest)
                .map_err(|e| vm.new_value_error(format!("展平失败: {e:?}")))?
                .ok_or_else(|| vm.new_value_error("该模型不绘制任何三角面（空场景？）"))?;
            // 节点号 → 骨骼号（骨架按 node 反查）
            let bone_of_node: Vec<i64> = mesh
                .skeleton
                .iter()
                .map(|b| b.node as i64)
                .collect();
            let mut out: Vec<PyObjectRef> = Vec::new();
            for s in &rig.skins {
                let joints: Vec<i64> = s
                    .joints
                    .iter()
                    .map(|&n| {
                        bone_of_node
                            .iter()
                            .position(|&x| x == n as i64)
                            .map_or(-1, |b| b as i64)
                    })
                    .collect();
                if joints.iter().any(|&j| j < 0) {
                    continue; // 这副蒙皮没进展平骨架，跳过
                }
                // 顶点是展平成「场景空间」的（网格节点及其祖先的变换已经烘进
                // positions），而 glTF 的 inverse_bind 是「网格节点局部」空间的，
                // 两者差一个网格节点世界矩阵 R：绑定姿态下恒有 骨世界 × 逆绑定
                // = R。把 R⁻¹ 右乘进逆绑定，绑定姿态回到单位阵，骨世界 × 逆绑定
                // 才是能直接作用在顶点上的那一份（等价于 three.js 的
                // bindMatrixInverse）。R 同时作为 bind_space 返回，供摆放用。
                let mut ibm: Vec<f32> = Vec::with_capacity(joints.len() * 16);
                for m in s.inverse_bind.iter().take(joints.len()) {
                    ibm.extend_from_slice(m);
                }
                let bind_space = if ibm.len() >= 16 {
                    let b0 = &mesh.skeleton[joints[0] as usize];
                    mat4_mul(&b0.matrix, &ibm[..16])
                } else {
                    [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0]
                };
                let rinv = mat4_inv_affine(&bind_space);
                for k in 0..joints.len() {
                    let m = mat4_mul(&ibm[k * 16..k * 16 + 16], &rinv);
                    ibm[k * 16..k * 16 + 16].copy_from_slice(&m);
                }
                // 全骨逆绑定：蒙皮着色器是按「骨骼号」取矩阵的，skin 只列了
                // 真正被蒙皮的关节，没列到的那几根若落到单位阵上会把顶点钉死。
                // 这里按静止姿态世界矩阵补全（世界矩阵求逆就是逆绑定），
                // 调用方不必再在 Python 里抄一遍 inv_rigid。
                let mut all: Vec<f32> = Vec::with_capacity(mesh.skeleton.len() * 16);
                for b in mesh.skeleton.iter() {
                    all.extend_from_slice(
                        &glam::Mat4::from_cols_array(&b.matrix)
                            .inverse()
                            .to_cols_array(),
                    );
                }
                for (k, &j) in joints.iter().enumerate() {
                    let j = j as usize;
                    if j * 16 + 16 <= all.len() {
                        all[j * 16..j * 16 + 16].copy_from_slice(&ibm[k * 16..k * 16 + 16]);
                    }
                }
                let d = vm.ctx.new_dict();
                let name = s.name.clone().unwrap_or_default();
                d.set_item("name", vm.ctx.new_str(name.as_str()).into(), vm)
                    .map_err(|e| vm.new_runtime_error(format!("蒙皮名写入失败: {e:?}")))?;
                let jl: Vec<PyObjectRef> = joints
                    .iter()
                    .map(|&j| vm.ctx.new_int(j).into())
                    .collect();
                d.set_item("joints", vm.ctx.new_list(jl).into(), vm)
                    .map_err(|e| vm.new_runtime_error(format!("关节表写入失败: {e:?}")))?;
                d.set_item("inverse_bind", floats(vm, ibm.iter()), vm)
                    .map_err(|e| vm.new_runtime_error(format!("逆绑定写入失败: {e:?}")))?;
                d.set_item("inverse_bind_all", floats(vm, all.iter()), vm)
                    .map_err(|e| vm.new_runtime_error(format!("全骨逆绑定写入失败: {e:?}")))?;
                d.set_item("bind_space", floats(vm, bind_space.iter()), vm)
                    .map_err(|e| vm.new_runtime_error(format!("绑定空间写入失败: {e:?}")))?;
                out.push(d.into());
            }
            Ok(vm.ctx.new_list(out).into())
        }

        /// animations() -> list[dict]：动画表——name / duration（秒）/
        /// channels（通道数）/ frame_rate（源里没写则 -1）。
        #[pymethod]
        fn animations(&self, vm: &VirtualMachine) -> PyResult<PyObjectRef> {
            let rig = self
                .doc
                .rig()
                .map_err(|e| vm.new_value_error(format!("读骨骼树失败: {e:?}")))?;
            let mut out: Vec<PyObjectRef> = Vec::new();
            for a in &rig.animations {
                let (t0, t1) = a.span();
                let d = vm.ctx.new_dict();
                let name = a.name.clone().unwrap_or_default();
                d.set_item("name", vm.ctx.new_str(name.as_str()).into(), vm)
                    .map_err(|e| vm.new_runtime_error(format!("动画名写入失败: {e:?}")))?;
                d.set_item(
                    "duration",
                    vm.ctx.new_float((t1 - t0) as f64).into(),
                    vm,
                )
                .map_err(|e| vm.new_runtime_error(format!("动画时长写入失败: {e:?}")))?;
                d.set_item(
                    "channels",
                    vm.ctx.new_int(a.channels.len() as i64).into(),
                    vm,
                )
                .map_err(|e| vm.new_runtime_error(format!("动画通道写入失败: {e:?}")))?;
                let rate = a.frame_rate.map_or(-1.0, |r| r);
                d.set_item("frame_rate", vm.ctx.new_float(rate).into(), vm)
                    .map_err(|e| vm.new_runtime_error(format!("帧率写入失败: {e:?}")))?;
                out.push(d.into());
            }
            Ok(vm.ctx.new_list(out).into())
        }

        /// bake(animation=-1, fps=30.0) -> dict：把动画按 fps 采样成
        /// **骨骼局部 TRS**（ozz 动画的形态）——times 是秒，locals 平铺
        /// 每帧每骨 10 个数（t3 r4 s3），骨序与 mesh()["bones"] 一致。
        /// animation=-1 只取静止姿态（一帧）。
        #[pymethod]
        fn bake(
            &self,
            args: BakeArgs,
            vm: &VirtualMachine,
        ) -> PyResult<PyObjectRef> {
            use rustpython_vm::TryFromObject;
            let anim = match args.animation {
                Some(o) => i64::try_from_object(vm, o)
                    .map_err(|_| vm.new_type_error("animation 要整数（-1 = 静止姿态）"))?,
                None => -1,
            };
            let fps = match args.fps {
                Some(o) => f64::try_from_object(vm, o)
                    .map_err(|_| vm.new_type_error("fps 要数字"))?,
                None => 30.0,
            }
            .max(1.0);

            let rig = self
                .doc
                .rig()
                .map_err(|e| vm.new_value_error(format!("读骨骼树失败: {e:?}")))?;
            let mesh = self
                .doc
                .flatten(Pose::Rest)
                .map_err(|e| vm.new_value_error(format!("展平失败: {e:?}")))?
                .ok_or_else(|| vm.new_value_error("该模型不绘制任何三角面（空场景？）"))?;
            let bones = &mesh.skeleton;
            if bones.is_empty() {
                return Err(vm.new_value_error("该模型没有骨架（无 skin）"));
            }

            let anim_idx = if anim < 0 { None } else { Some(anim as usize) };
            if let Some(a) = anim_idx {
                if rig.animations.get(a).is_none() {
                    return Err(vm.new_value_error(format!(
                        "动画号 {a} 越界（共 {} 条）",
                        rig.animations.len()
                    )));
                }
            }
            let (t0, t1) = anim_idx
                .and_then(|a| rig.animations.get(a))
                .map(|a| a.span())
                .unwrap_or((0.0, 0.0));
            let frames = if anim_idx.is_some() {
                ((t1 - t0) as f64 * fps).round() as usize + 1
            } else {
                1
            };

            let mut times: Vec<f32> = Vec::with_capacity(frames);
            let mut locals: Vec<f32> = Vec::with_capacity(frames * bones.len() * 10);
            let mut pose = Vec::new();
            for f in 0..frames {
                let t = if anim_idx.is_some() {
                    t0 + (f as f32) / (fps as f32)
                } else {
                    0.0
                };
                // 时间轴从 0 起（动画首帧常在 t>0——ozz 的采样缓存
                // 假定 ratio 0 对应第一个时间点，不归零会在起点回退）
                times.push(t - t0);
                rig.pose_into(anim_idx, t, &mut pose);
                let world = rig.world(&pose);
                for (bi, b) in bones.iter().enumerate() {
                    let w = world
                        .get(b.node)
                        .map(|m| glam::Mat4::from_cols_array(m))
                        .unwrap_or(glam::Mat4::IDENTITY);
                    let local = match b.parent.and_then(|p| bones.get(p)).and_then(|pb| world.get(pb.node)) {
                        Some(pw) => glam::Mat4::from_cols_array(pw).inverse() * w,
                        None => w,
                    };
                    locals.extend_from_slice(&trs_of(local));
                    let _ = bi;
                }
            }

            let d = vm.ctx.new_dict();
            let set = |k: &str, v: PyObjectRef| {
                d.set_item(k, v, vm)
                    .map_err(|e| vm.new_runtime_error(format!("字典写入 {k} 失败: {e:?}")))
            };
            set("times", f32_array(vm, &times))?;
            set("locals", f32_array(vm, &locals))?;
            set("bones", vm.ctx.new_int(bones.len() as i64).into())?;
            set("frames", vm.ctx.new_int(frames as i64).into())?;
            set("duration", vm.ctx.new_float((t1 - t0) as f64).into())?;
            Ok(d.into())
        }

        /// materials() -> list[dict]：材质表（glTF 金属-粗糙度模型）。
        /// 每项：name / color[4]（线性 RGBA）/ metallic / roughness /
        /// double_sided / alpha_cutoff（无则 -1）/ unlit /
        /// color_image·normal_image·metallic_roughness_image·
        /// occlusion_image（贴图号，指向 images()，无则 -1）。
        #[pymethod]
        fn materials(&self, vm: &VirtualMachine) -> PyResult<PyObjectRef> {
            let m = self
                .doc
                .flatten(Pose::Rest)
                .map_err(|e| vm.new_value_error(format!("展平失败: {e:?}")))?
                .ok_or_else(|| vm.new_value_error("该模型不绘制任何三角面（空场景？）"))?;

            let d_err = |e: rustpython_vm::builtins::PyBaseExceptionRef| {
                vm.new_runtime_error(format!("字典写入失败: {e:?}"))
            };
            let mut out: Vec<PyObjectRef> = Vec::with_capacity(m.materials.len());
            for mat in &m.materials {
                let d = vm.ctx.new_dict();
                let tex = |i: Option<usize>| -> PyObjectRef {
                    vm.ctx.new_int(i.map(|v| v as i64).unwrap_or(-1)).into()
                };
                d.set_item("name", vm.ctx.new_str(mat.name.as_str()).into(), vm)
                    .map_err(d_err)?;
                d.set_item("color", floats(vm, mat.color.iter()), vm)
                    .map_err(d_err)?;
                d.set_item("metallic", vm.ctx.new_float(mat.metallic as f64).into(), vm)
                    .map_err(d_err)?;
                d.set_item("roughness", vm.ctx.new_float(mat.roughness as f64).into(), vm)
                    .map_err(d_err)?;
                d.set_item(
                    "double_sided",
                    vm.ctx.new_bool(mat.double_sided).into(),
                    vm,
                )
                .map_err(d_err)?;
                d.set_item(
                    "alpha_cutoff",
                    vm.ctx
                        .new_float(mat.alpha_cutoff.map(|v| v as f64).unwrap_or(-1.0))
                        .into(),
                    vm,
                )
                .map_err(d_err)?;
                d.set_item("unlit", vm.ctx.new_bool(mat.unlit).into(), vm)
                    .map_err(d_err)?;
                d.set_item("emissive", floats(vm, mat.emissive.iter()), vm)
                    .map_err(d_err)?;
                d.set_item("color_image", tex(mat.color_image), vm)
                    .map_err(d_err)?;
                d.set_item("normal_image", tex(mat.normal_image), vm)
                    .map_err(d_err)?;
                d.set_item(
                    "metallic_roughness_image",
                    tex(mat.metallic_roughness_image),
                    vm,
                )
                .map_err(d_err)?;
                d.set_item("occlusion_image", tex(mat.occlusion_image), vm)
                    .map_err(d_err)?;
                out.push(d.into());
            }
            Ok(vm.ctx.new_list(out).into())
        }

        /// images() -> list[dict]：材质引用的贴图，每项 {mime, data}——
        /// data 是 PNG/JPEG 原字节（可直接
        /// `pygame.image.load_from_bytes(data)`）。展平后才有的贴图
        /// （内嵌/外部文件都已读进文档）都在这里。
        #[pymethod]
        fn images(&self, vm: &VirtualMachine) -> PyResult<PyObjectRef> {
            let m = self
                .doc
                .flatten(Pose::Rest)
                .map_err(|e| vm.new_value_error(format!("展平失败: {e:?}")))?
                .ok_or_else(|| vm.new_value_error("该模型不绘制任何三角面（空场景？）"))?;

            let d_err = |e: rustpython_vm::builtins::PyBaseExceptionRef| {
                vm.new_runtime_error(format!("字典写入失败: {e:?}"))
            };
            let mut out: Vec<PyObjectRef> = Vec::with_capacity(m.images.len());
            for img in &m.images {
                let d = vm.ctx.new_dict();
                d.set_item("mime", vm.ctx.new_str(img.mime).into(), vm)
                    .map_err(d_err)?;
                d.set_item("data", vm.ctx.new_bytes(img.bytes.to_vec()).into(), vm)
                    .map_err(d_err)?;
                out.push(d.into());
            }
            Ok(vm.ctx.new_list(out).into())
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

