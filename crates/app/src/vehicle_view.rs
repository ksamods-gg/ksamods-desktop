//! The 3D vehicle preview (M13): a vehicle built from the player's own
//! game files, drawn with wgpu off screen and shown as an image. Dragging
//! turns it, the wheel zooms; each change draws a new frame.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use gpui_kit::component::notification::Notification;
use gpui_kit::component::{ActiveTheme, WindowExt, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use ksamods_ops::preview::Model;
use rust_i18n::t;
use wgpu::util::DeviceExt as _;

/// The picture's size in the dialog, in logical pixels.
const WIDTH: f32 = 720.;
const HEIGHT: f32 = 460.;
const SAMPLES: u32 = 4;
/// BGRA, as GPUI keeps its images, so the read-back rows are a frame as is.
const COLOR: wgpu::TextureFormat = wgpu::TextureFormat::Bgra8UnormSrgb;
const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

/// Loads the model with `load` off the UI thread, then shows it in a
/// dialog titled `title`.
pub fn open(
    title: String,
    load: impl FnOnce() -> Result<Model, String> + Send + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let work = cx.background_spawn(async move {
        let model = load()?;
        Gpu::new(&model).await
    });
    window
        .spawn(cx, async move |cx| {
            let gpu = work.await;
            let _ = cx.update(|window, cx| match gpu {
                Err(e) => window.push_notification(Notification::error(e), cx),
                Ok(gpu) => {
                    let missing = gpu.missing;
                    let viewer = cx.new(|_| Viewer {
                        gpu,
                        yaw: 0.6,
                        pitch: 0.35,
                        zoom: 1.0,
                        drag: None,
                        frame: None,
                        shown: None,
                        dirty: true,
                    });
                    window.open_alert_dialog(cx, move |alert, _, cx| {
                        let muted = cx.theme().muted_foreground;
                        let note = if missing > 0 {
                            t!("preview.missing", count = missing).to_string()
                        } else {
                            t!("preview.hint").to_string()
                        };
                        let closing = viewer.clone();
                        alert
                            .title(title.clone())
                            .width(px(WIDTH + 48.))
                            .child(
                                v_flex()
                                    .gap_2()
                                    .child(viewer.clone())
                                    .child(div().text_sm().text_color(muted).child(note)),
                            )
                            .ok_text(t!("preview.close").to_string())
                            .on_close(move |_, window, cx| {
                                let frames =
                                    closing.update(cx, |v, _| [v.frame.take(), v.shown.take()]);
                                for frame in frames.into_iter().flatten() {
                                    cx.drop_image(frame, Some(window));
                                }
                            })
                    });
                }
            });
        })
        .detach();
}

/// A thumbnail's size in pixels.
const THUMB: (u32, u32) = (320, 200);

/// `<app dir>/cache/vehicles`: one PNG per vehicle as last drawn.
pub fn thumbnails_dir() -> Option<PathBuf> {
    ksamods_ops::ksamods_store::paths::app_dir()
        .map(|d| d.join("cache").join("vehicles"))
        .ok()
}

/// A picture of the instance's vehicle, from the cache when the vehicle and
/// its parts haven't changed since; drawn and saved otherwise.
pub async fn thumbnail(instance: &str, name: &str) -> Result<PathBuf, String> {
    let fail = |e: ksamods_ops::Error| ksamods_ops::text::error(&e);
    let dir = thumbnails_dir().ok_or("no app folder")?;
    let hash = ksamods_ops::preview::vehicle_hash(Some(instance), name).map_err(fail)?;
    let path = dir.join(format!("{hash:016x}.png"));
    // Marked as just used, so the cache pruning keeps it.
    if let Ok(file) = std::fs::File::options().write(true).open(&path) {
        let _ = file.set_modified(std::time::SystemTime::now());
        return Ok(path);
    }
    let model = ksamods_ops::preview::vehicle(Some(instance), name).map_err(fail)?;
    let mut gpu = Gpu::new(&model).await?;
    drop(model);
    let (w, h) = THUMB;
    let mut pixels = gpu.draw(w, h, 0.6, 0.35, 1.0);
    for px in pixels.as_chunks_mut::<4>().0 {
        px.swap(0, 2);
    }
    let save = || -> Result<(), String> {
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let tmp = path.with_extension("tmp");
        image::save_buffer_with_format(
            &tmp,
            &pixels,
            w,
            h,
            image::ExtendedColorType::Rgba8,
            image::ImageFormat::Png,
        )
        .map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, &path).map_err(|e| e.to_string())
    };
    save()?;
    Ok(path)
}

struct Viewer {
    gpu: Gpu,
    yaw: f32,
    pitch: f32,
    /// Distance as a multiple of the one that fits the whole vehicle.
    zoom: f32,
    drag: Option<Point<Pixels>>,
    frame: Option<Arc<RenderImage>>,
    /// The frame before, still on screen (and maybe in the GPU's queue)
    /// until this one is painted; dropped when the next one comes.
    shown: Option<Arc<RenderImage>>,
    /// The view changed since the last frame; drawn once at the next render,
    /// however many mouse events came in between.
    dirty: bool,
}

impl Viewer {
    fn redraw(&mut self, window: &mut Window, cx: &mut App) {
        let scale = window.scale_factor();
        let (w, h) = ((WIDTH * scale) as u32, (HEIGHT * scale) as u32);
        let bgra = self.gpu.draw(w, h, self.yaw, self.pitch, self.zoom);
        // GPUI's own frame type: BGRA bytes in an `RgbaImage`.
        let Some(buffer) = image::RgbaImage::from_raw(w, h, bgra) else {
            return;
        };
        let frame = Arc::new(RenderImage::new([image::Frame::new(buffer)]));
        let before = self.frame.replace(frame);
        if let Some(old) = std::mem::replace(&mut self.shown, before) {
            cx.drop_image(old, Some(window));
        }
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        self.dirty = true;
        cx.notify();
    }
}

impl Render for Viewer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if std::mem::take(&mut self.dirty) {
            self.redraw(window, cx);
        }
        div()
            .w(px(WIDTH))
            .h(px(HEIGHT))
            .rounded_md()
            .overflow_hidden()
            .bg(cx.theme().muted)
            .when_some(self.frame.clone(), |d, frame| {
                d.child(img(frame).size_full())
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &MouseDownEvent, _, _| this.drag = Some(e.position)),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, _| this.drag = None),
            )
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
                let Some(last) = this.drag else { return };
                if e.pressed_button != Some(MouseButton::Left) {
                    this.drag = None;
                    return;
                }
                let d = e.position - last;
                this.drag = Some(e.position);
                this.yaw -= f32::from(d.x) * 0.01;
                this.pitch = (this.pitch + f32::from(d.y) * 0.01).clamp(-1.5, 1.5);
                this.changed(cx);
            }))
            .on_scroll(cx.listener(|this, e: &ScrollEvent, _, cx| {
                let dy = f32::from(e.delta.pixel_delta(px(20.)).y);
                this.zoom = (this.zoom * (1.0 - dy * 0.002)).clamp(0.2, 4.0);
                this.changed(cx);
            }))
    }
}

/// One draw call: every triangle with the same texture, already placed.
struct Batch {
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    count: u32,
    texture: wgpu::BindGroup,
    glass: bool,
}

/// What draws one size of frame.
struct Targets {
    size: (u32, u32),
    color: wgpu::TextureView,
    resolve: wgpu::Texture,
    depth: wgpu::TextureView,
    readback: wgpu::Buffer,
    row: u32,
}

struct Gpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
    pipeline: wgpu::RenderPipeline,
    /// See-through, drawn last without writing depth.
    glass: wgpu::RenderPipeline,
    uniforms: wgpu::Buffer,
    camera: wgpu::BindGroup,
    batches: Vec<Batch>,
    center: [f32; 3],
    radius: f32,
    /// Which way is up in the picture, and the way the camera first faces
    /// across it.
    up: [f32; 3],
    side: [f32; 3],
    /// Parts the files didn't have, drawn as boxes.
    missing: usize,
    targets: Option<Targets>,
}

const SHADER: &str = r#"
struct U { view_proj: mat4x4<f32>, light: vec4<f32> };
@group(0) @binding(0) var<uniform> u: U;
@group(1) @binding(0) var tex: texture_2d<f32>;
@group(1) @binding(1) var samp: sampler;
struct V { @builtin(position) pos: vec4<f32>, @location(0) n: vec3<f32>, @location(1) uv: vec2<f32> };
@vertex fn vs(@location(0) p: vec3<f32>, @location(1) n: vec3<f32>, @location(2) uv: vec2<f32>) -> V {
    var v: V;
    v.pos = u.view_proj * vec4<f32>(p, 1.0);
    v.n = n;
    v.uv = uv;
    return v;
}
@fragment fn fs(v: V) -> @location(0) vec4<f32> {
    let c = textureSample(tex, samp, v.uv).rgb;
    let n = normalize(v.n);
    // Lit from the camera's side and a little above, both faces alike.
    let l = abs(dot(n, u.light.xyz)) * 0.7 + 0.3;
    return vec4<f32>(c * l, 1.0);
}
@fragment fn fs_glass(v: V) -> @location(0) vec4<f32> {
    let l = abs(dot(normalize(v.n), u.light.xyz)) * 0.5 + 0.5;
    return vec4<f32>(vec3<f32>(0.55, 0.7, 0.85) * l, 0.3);
}
"#;

/// Vertex: position, normal, uv.
type Vertex = [f32; 8];
/// Vertices and the indices into them.
type Triangles = (Vec<Vertex>, Vec<u32>);

impl Gpu {
    async fn new(model: &Model) -> Result<Gpu, String> {
        let fail =
            |e: &dyn std::fmt::Display| t!("preview.no_gpu", error = e.to_string()).to_string();
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapter = instance
            .request_adapter(&Default::default())
            .await
            .map_err(|e| fail(&e))?;
        let bc = adapter
            .features()
            .contains(wgpu::Features::TEXTURE_COMPRESSION_BC);
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                required_features: if bc {
                    wgpu::Features::TEXTURE_COMPRESSION_BC
                } else {
                    wgpu::Features::empty()
                },
                required_limits: adapter.limits(),
                ..Default::default()
            })
            .await
            .map_err(|e| fail(&e))?;
        // A wgpu error would otherwise end the app.
        device.on_uncaptured_error(Arc::new(|error| tracing::warn!(%error, "preview gpu")));

        let camera_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let texture_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: None,
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[Some(&camera_layout), Some(&texture_layout)],
            immediate_size: 0,
        });
        let make = |glass: bool| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: None,
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs"),
                    compilation_options: Default::default(),
                    buffers: &[Some(wgpu::VertexBufferLayout {
                        array_stride: size_of::<Vertex>() as u64,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x2],
                    })],
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH,
                    depth_write_enabled: Some(!glass),
                    depth_compare: Some(wgpu::CompareFunction::Less),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: wgpu::MultisampleState {
                    count: SAMPLES,
                    ..Default::default()
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(if glass { "fs_glass" } else { "fs" }),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: COLOR,
                        blend: glass.then_some(wgpu::BlendState::ALPHA_BLENDING),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let (pipeline, glass) = (make(false), make(true));
        let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: 80,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let camera = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &camera_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniforms.as_entire_binding(),
            }],
        });

        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            anisotropy_clamp: 8,
            ..Default::default()
        });
        let bind = |view: &wgpu::TextureView| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &texture_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&sampler),
                    },
                ],
            })
        };
        let plain = upload(
            &device,
            &queue,
            (1, 1),
            wgpu::TextureFormat::Rgba8UnormSrgb,
            4,
            &[vec![200, 200, 200, 255]],
        )
        .expect("one pixel");
        let textures: Vec<Option<wgpu::BindGroup>> = model
            .textures
            .iter()
            .map(|t| {
                let (format, block) = texture_format(t.vk_format, bc)?;
                let view = upload(
                    &device,
                    &queue,
                    (t.width, t.height),
                    format,
                    block,
                    &t.levels,
                )?;
                Some(bind(&view))
            })
            .collect();

        // Every triangle placed once, grouped by texture and glass.
        let mut groups: HashMap<(Option<usize>, bool), Triangles> = HashMap::new();
        let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
        let (mut sum, mut count) = ([0f64; 3], 0usize);
        let mut place = |key: (Option<usize>, bool),
                         m: &ksamods_ops::preview::Mat4,
                         positions: &[[f32; 3]],
                         normals: &[[f32; 3]],
                         uvs: &[[f32; 2]],
                         indices: &[u32]| {
            let (vs, is) = groups.entry(key).or_default();
            let base = vs.len() as u32;
            for (i, p) in positions.iter().enumerate() {
                let w = point(m, *p, 1.0);
                let n = normals.get(i).map_or([1., 0., 0.], |n| point(m, *n, 0.0));
                let uv = uvs.get(i).copied().unwrap_or_default();
                for k in 0..3 {
                    lo[k] = lo[k].min(w[k]);
                    hi[k] = hi[k].max(w[k]);
                    sum[k] += f64::from(w[k]);
                }
                count += 1;
                vs.push([w[0], w[1], w[2], n[0], n[1], n[2], uv[0], uv[1]]);
            }
            is.extend(indices.iter().map(|i| base + i));
        };
        for d in &model.draws {
            let mesh = &model.meshes[d.mesh];
            let key = d
                .texture
                .filter(|t| textures.get(*t).is_some_and(Option::is_some));
            place(
                (key, d.glass),
                &d.transform,
                &mesh.positions,
                &mesh.normals,
                &mesh.uvs,
                &mesh.indices,
            );
        }
        let (cube_p, cube_n, cube_i) = cube();
        for (_, m) in &model.missing {
            place((None, false), m, &cube_p, &cube_n, &[], &cube_i);
        }
        if groups.is_empty() {
            return Err(t!("preview.empty").to_string());
        }
        let batches = groups
            .into_iter()
            .map(|((key, glass), (vs, is))| Batch {
                vertices: device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: None,
                    contents: &vs
                        .iter()
                        .flatten()
                        .flat_map(|f| f.to_le_bytes())
                        .collect::<Vec<_>>(),
                    usage: wgpu::BufferUsages::VERTEX,
                }),
                indices: device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: None,
                    contents: &is.iter().flat_map(|i| i.to_le_bytes()).collect::<Vec<_>>(),
                    usage: wgpu::BufferUsages::INDEX,
                }),
                count: is.len() as u32,
                texture: match key {
                    Some(t) => textures[t].clone().expect("filtered"),
                    None => bind(&plain),
                },
                glass,
            })
            .collect();
        let center = [0, 1, 2].map(|k| (lo[k] + hi[k]) / 2.);
        let radius = ((0..3).map(|k| (hi[k] - lo[k]).powi(2)).sum::<f32>().sqrt() / 2.).max(0.5);
        let centroid = sum.map(|s| (s / count.max(1) as f64) as f32);
        let (up, side) = up_axis([0, 1, 2].map(|k| hi[k] - lo[k]), center, centroid);
        Ok(Gpu {
            device,
            queue,
            pipeline,
            glass,
            uniforms,
            camera,
            batches,
            center,
            radius,
            up,
            side,
            missing: model.missing.len(),
            targets: None,
        })
    }

    /// One frame of `w`×`h` pixels, BGRA rows top to bottom.
    fn draw(&mut self, w: u32, h: u32, yaw: f32, pitch: f32, zoom: f32) -> Vec<u8> {
        if self.targets.as_ref().is_none_or(|t| t.size != (w, h)) {
            self.targets = Some(targets(&self.device, w, h));
        }
        let t = self.targets.as_ref().expect("made above");

        let fov = 0.7_f32;
        let dist = self.radius / (fov / 2.).sin() * zoom;
        let (u, a) = (self.up, self.side);
        let b = cross(u, a);
        let dir = [0, 1, 2]
            .map(|k| u[k] * pitch.sin() + pitch.cos() * (a[k] * yaw.cos() + b[k] * yaw.sin()));
        let eye = [0, 1, 2].map(|k| self.center[k] + dir[k] * dist);
        let view = look_at(eye, self.center, u);
        let near = (dist - self.radius * 1.5).max(dist * 0.01);
        let proj = perspective(fov, w as f32 / h as f32, near, dist + self.radius * 1.5);
        let vp = ksamods_ops::preview::mul(&proj, &view);
        let light = normalize([0, 1, 2].map(|k| dir[k] + u[k] * 0.5));
        let mut bytes: Vec<u8> = vp.iter().flatten().flat_map(|f| f.to_le_bytes()).collect();
        bytes.extend(
            [light[0], light[1], light[2], 0.]
                .iter()
                .flat_map(|f| f.to_le_bytes()),
        );
        self.queue.write_buffer(&self.uniforms, 0, &bytes);

        let mut encoder = self.device.create_command_encoder(&Default::default());
        {
            let resolve = t.resolve.create_view(&Default::default());
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: None,
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &t.color,
                    depth_slice: None,
                    resolve_target: Some(&resolve),
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: 0.02,
                            g: 0.025,
                            b: 0.035,
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Discard,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &t.depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Discard,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_bind_group(0, &self.camera, &[]);
            // Glass last, over what's behind it.
            for glass in [false, true] {
                pass.set_pipeline(if glass { &self.glass } else { &self.pipeline });
                for b in self.batches.iter().filter(|b| b.glass == glass) {
                    pass.set_bind_group(1, &b.texture, &[]);
                    pass.set_vertex_buffer(0, b.vertices.slice(..));
                    pass.set_index_buffer(b.indices.slice(..), wgpu::IndexFormat::Uint32);
                    pass.draw_indexed(0..b.count, 0, 0..1);
                }
            }
        }
        encoder.copy_texture_to_buffer(
            t.resolve.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &t.readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(t.row),
                    rows_per_image: None,
                },
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
        self.queue.submit([encoder.finish()]);
        let slice = t.readback.slice(..);
        slice.map_async(wgpu::MapMode::Read, |_| {});
        let _ = self.device.poll(wgpu::PollType::wait_indefinitely());
        let mut out = Vec::with_capacity((w * h * 4) as usize);
        match slice.get_mapped_range() {
            Ok(data) => {
                for row in data.chunks(t.row as usize).take(h as usize) {
                    out.extend_from_slice(&row[..(w * 4) as usize]);
                }
            }
            Err(error) => {
                tracing::warn!(%error, "preview readback");
                out.resize((w * h * 4) as usize, 0);
                return out;
            }
        }
        t.readback.unmap();
        out
    }
}

/// The wgpu format for a KTX2 `vkFormat`, with its bytes per 4×4 block (or
/// per pixel). Diffuse textures are colour, so they're read as sRGB
/// whatever the file says.
fn texture_format(vk: u32, bc: bool) -> Option<(wgpu::TextureFormat, u32)> {
    use wgpu::TextureFormat as F;
    let found = match vk {
        37 | 43 => (F::Rgba8UnormSrgb, 4),
        131..=134 => (F::Bc1RgbaUnormSrgb, 8),
        139 => (F::Bc4RUnorm, 8),
        141 => (F::Bc5RgUnorm, 16),
        145 | 146 => (F::Bc7RgbaUnormSrgb, 16),
        _ => return None,
    };
    (bc || !found.0.is_compressed()).then_some(found)
}

/// Rockets stand on +X, as the game stacks them. Something about as wide as
/// it is long (a plane's wings) lies flat instead: up is its thinnest other
/// axis, toward the side holding more of it (the fuselage over the gear).
fn up_axis(extent: [f32; 3], center: [f32; 3], centroid: [f32; 3]) -> ([f32; 3], [f32; 3]) {
    let axis = |k: usize, sign: f32| {
        let mut v = [0.; 3];
        v[k] = sign;
        v
    };
    if extent[1].max(extent[2]) < extent[0] * 0.6 {
        return (axis(0, 1.), axis(1, 1.));
    }
    let k = if extent[1] < extent[2] { 1 } else { 2 };
    let sign = if centroid[k] < center[k] { -1. } else { 1. };
    (axis(k, sign), axis(0, 1.))
}

/// The texture with every level that's whole, or `None` when even the
/// first isn't.
fn upload(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    (width, height): (u32, u32),
    format: wgpu::TextureFormat,
    block_bytes: u32,
    levels: &[Vec<u8>],
) -> Option<wgpu::TextureView> {
    let size = wgpu::Extent3d {
        width,
        height,
        depth_or_array_layers: 1,
    };
    let compressed = format.is_compressed();
    // Each level's size in pixels as stored (whole blocks) and its rows.
    let layout = |level: u32| {
        let physical = size
            .mip_level_size(level, wgpu::TextureDimension::D2)
            .physical_size(format);
        let (cols, rows) = if compressed {
            (physical.width / 4, physical.height / 4)
        } else {
            (physical.width, physical.height)
        };
        (physical, cols * block_bytes, rows)
    };
    if compressed && (width % 4 != 0 || height % 4 != 0) {
        return None;
    }
    let whole = levels
        .iter()
        .take(size.max_mips(wgpu::TextureDimension::D2) as usize)
        .enumerate()
        .take_while(|(i, data)| {
            let (_, row, rows) = layout(*i as u32);
            data.len() >= (row * rows) as usize
        })
        .count() as u32;
    if whole == 0 {
        return None;
    }
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size,
        mip_level_count: whole,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    for (level, data) in levels.iter().take(whole as usize).enumerate() {
        let (physical, row, rows) = layout(level as u32);
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: level as u32,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            data,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(row),
                rows_per_image: Some(rows),
            },
            physical,
        );
    }
    Some(texture.create_view(&Default::default()))
}

fn targets(device: &wgpu::Device, w: u32, h: u32) -> Targets {
    let size = wgpu::Extent3d {
        width: w,
        height: h,
        depth_or_array_layers: 1,
    };
    let texture = |format, samples, usage| {
        device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size,
            mip_level_count: 1,
            sample_count: samples,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage,
            view_formats: &[],
        })
    };
    let attach = wgpu::TextureUsages::RENDER_ATTACHMENT;
    let row = (w * 4).div_ceil(256) * 256;
    Targets {
        size: (w, h),
        color: texture(COLOR, SAMPLES, attach).create_view(&Default::default()),
        resolve: texture(COLOR, 1, attach | wgpu::TextureUsages::COPY_SRC),
        depth: texture(DEPTH, SAMPLES, attach).create_view(&Default::default()),
        readback: device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: (row * h) as u64,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        }),
        row,
    }
}

/// `m` applied to `p`; `w` 0 for a direction (normalized), 1 for a point.
fn point(m: &ksamods_ops::preview::Mat4, p: [f32; 3], w: f32) -> [f32; 3] {
    let v = [0, 1, 2].map(|r| m[0][r] * p[0] + m[1][r] * p[1] + m[2][r] * p[2] + m[3][r] * w);
    if w == 0.0 { normalize(v) } else { v }
}

fn normalize(v: [f32; 3]) -> [f32; 3] {
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt().max(1e-6);
    v.map(|c| c / l)
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// Right-handed view matrix, column-major.
fn look_at(eye: [f32; 3], at: [f32; 3], up: [f32; 3]) -> [[f32; 4]; 4] {
    let f = normalize([0, 1, 2].map(|k| at[k] - eye[k]));
    let s = normalize(cross(f, up));
    let u = cross(s, f);
    [
        [s[0], u[0], -f[0], 0.],
        [s[1], u[1], -f[1], 0.],
        [s[2], u[2], -f[2], 0.],
        [-dot(s, eye), -dot(u, eye), dot(f, eye), 1.],
    ]
}

/// Perspective with depth 0..1, column-major.
fn perspective(fovy: f32, aspect: f32, near: f32, far: f32) -> [[f32; 4]; 4] {
    let f = 1. / (fovy / 2.).tan();
    [
        [f / aspect, 0., 0., 0.],
        [0., f, 0., 0.],
        [0., 0., far / (near - far), -1.],
        [0., 0., near * far / (near - far), 0.],
    ]
}

/// A 1 m box, for parts the files don't have.
fn cube() -> (Vec<[f32; 3]>, Vec<[f32; 3]>, Vec<u32>) {
    let (mut p, mut n, mut i) = (Vec::new(), Vec::new(), Vec::new());
    for axis in 0..3 {
        for sign in [-0.5_f32, 0.5] {
            let (a, b) = ((axis + 1) % 3, (axis + 2) % 3);
            let base = p.len() as u32;
            for (x, y) in [(-0.5, -0.5), (0.5, -0.5), (0.5, 0.5), (-0.5, 0.5)] {
                let mut v = [0.; 3];
                v[axis] = sign;
                v[a] = x;
                v[b] = y;
                p.push(v);
                let mut nv = [0.; 3];
                nv[axis] = sign.signum();
                n.push(nv);
            }
            i.extend([0, 1, 2, 0, 2, 3].map(|k| base + k));
        }
    }
    (p, n, i)
}

#[cfg(test)]
mod tests {
    use super::{cube, look_at, perspective};

    #[test]
    fn the_camera_puts_the_target_ahead() {
        let view = look_at([10., 0., 0.], [0., 0., 0.], [0., 1., 0.]);
        let proj = perspective(0.7, 1.5, 1., 20.);
        let m = ksamods_ops::preview::mul(&proj, &view);
        let clip = [0, 1, 2, 3].map(|r| m[3][r]);
        // The target is in the middle of the picture, inside the depth range.
        assert!(clip[0].abs() < 1e-5 && clip[1].abs() < 1e-5);
        let z = clip[2] / clip[3];
        assert!((0.0..1.0).contains(&z), "{z}");
        assert_eq!(cube().2.len(), 36);
    }
}
