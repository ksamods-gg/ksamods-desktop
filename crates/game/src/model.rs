//! A vehicle as triangles and textures, for the 3D preview (M13). Read at
//! run time from the player's own game install and mods; nothing of the
//! game ships with ksamods.
//!
//! The chain: a vehicle's `RootPartRef`/`PartRef` names a `<Part>` by
//! `InstanceOf` and places it (absolute position, Euler rotation in
//! radians). The part lists its `<SubPart>`s, each placed relative to the
//! part. A subpart's `<PartModel>` names a mesh in a `<MeshAtlas>` `.glb`
//! of the same file and a `<PbrMaterial>`, whose `Diffuse` is a KTX2
//! texture.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Column-major 4x4.
pub type Mat4 = [[f32; 4]; 4];

pub const IDENTITY: Mat4 = [
    [1., 0., 0., 0.],
    [0., 1., 0., 0.],
    [0., 0., 1., 0.],
    [0., 0., 0., 1.],
];

pub fn mul(a: &Mat4, b: &Mat4) -> Mat4 {
    let mut out = [[0.; 4]; 4];
    for (c, col) in out.iter_mut().enumerate() {
        for (r, cell) in col.iter_mut().enumerate() {
            *cell = (0..4).map(|k| a[k][r] * b[c][k]).sum();
        }
    }
    out
}

/// Translation, then rotation, then scale, as the game's `Transform`.
// ponytail: Euler order Y·X·Z (yaw, pitch, roll, as .NET's
// CreateFromYawPitchRoll); check against the game if a rotated part looks off.
fn trs(t: [f32; 3], r: [f32; 3], s: [f32; 3]) -> Mat4 {
    let rot = |axis: usize, a: f32| {
        let (sin, cos) = a.sin_cos();
        let mut m = IDENTITY;
        let (i, j) = match axis {
            0 => (1, 2),
            1 => (2, 0),
            _ => (0, 1),
        };
        m[i][i] = cos;
        m[j][j] = cos;
        m[i][j] = sin;
        m[j][i] = -sin;
        m
    };
    let r = mul(&mul(&rot(1, r[1]), &rot(0, r[0])), &rot(2, r[2]));
    let mut m = IDENTITY;
    m[3] = [t[0], t[1], t[2], 1.];
    let mut scale = IDENTITY;
    for (i, v) in s.iter().enumerate() {
        scale[i][i] = *v;
    }
    mul(&mul(&m, &r), &scale)
}

/// The `<Transform>` child of `node`, identity when absent.
fn transform(node: roxmltree::Node) -> Mat4 {
    let Some(t) = node.children().find(|c| c.has_tag_name("Transform")) else {
        return IDENTITY;
    };
    let vec = |name: &str, default: f32| {
        let el = t.children().find(|c| c.has_tag_name(name));
        let get = |a: &str| {
            el.and_then(|e| e.attribute(a))
                .and_then(|v| v.parse().ok())
                .unwrap_or(default)
        };
        [get("X"), get("Y"), get("Z")]
    };
    trs(vec("Position", 0.), vec("Rotation", 0.), vec("Scale", 1.))
}

pub struct Mesh {
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub uvs: Vec<[f32; 2]>,
    pub indices: Vec<u32>,
}

/// The mip levels as stored, largest first: `vk_format` is the KTX2
/// `vkFormat` (BC1/4/5/7 or RGBA8), already out of its Zstandard wrapper.
pub struct Texture {
    pub vk_format: u32,
    pub width: u32,
    pub height: u32,
    pub levels: Vec<Vec<u8>>,
}

pub struct Draw {
    pub mesh: usize,
    pub texture: Option<usize>,
    pub transform: Mat4,
    /// A window: drawn see-through, after everything else.
    pub glass: bool,
}

#[derive(Default)]
pub struct Model {
    pub meshes: Vec<Mesh>,
    pub textures: Vec<Texture>,
    pub draws: Vec<Draw>,
    /// Part ids no installed content defines; the preview draws a box.
    pub missing: Vec<(String, Mat4)>,
}

struct SubPartDef {
    /// (mesh name, material id, is glass)
    models: Vec<(String, Option<String>, bool)>,
    /// The atlases declared in the same file.
    atlases: Vec<PathBuf>,
}

struct PartDef {
    /// (subpart id, placement in the part)
    subparts: Vec<(String, Mat4)>,
    /// The part's own models, like a subpart's.
    own: SubPartDef,
}

/// Every part, subpart, material and texture the given content folders
/// define (the game's `Content/*` and the instance's mods).
#[derive(Default)]
pub struct Library {
    parts: HashMap<String, PartDef>,
    subparts: HashMap<String, SubPartDef>,
    /// Material id -> diffuse texture id.
    materials: HashMap<String, String>,
    textures: HashMap<String, PathBuf>,
}

impl Library {
    /// Reads the XML files under each folder; files that don't parse are
    /// skipped, as the game reports and skips them.
    pub fn load(folders: &[PathBuf]) -> Library {
        let mut lib = Library::default();
        for folder in folders {
            let mut files = Vec::new();
            xml_files(folder, &mut files);
            for file in files {
                if let Ok(text) = std::fs::read_to_string(&file)
                    && let Ok(doc) = roxmltree::Document::parse(&text)
                {
                    lib.read(&doc, file.parent().unwrap_or(folder));
                }
            }
        }
        lib
    }

    fn read(&mut self, doc: &roxmltree::Document, dir: &Path) {
        let root = doc.root_element();
        let path = |n: roxmltree::Node| n.attribute("Path").map(|p| dir.join(p));
        let atlases: Vec<PathBuf> = root
            .children()
            .filter(|n| n.has_tag_name("MeshAtlas") && n.attribute("HostOnly") != Some("true"))
            .filter_map(path)
            .collect();
        let models = |n: roxmltree::Node| -> Vec<(String, Option<String>, bool)> {
            n.descendants()
                // Tanks are `PartModelDynamic`. Colliders, interiors and
                // the `MeshView` models aren't seen from outside.
                .filter(|c| {
                    ["PartModel", "PartModelDynamic", "PartModelGlass"]
                        .iter()
                        .any(|t| c.has_tag_name(*t))
                })
                .filter_map(|m| {
                    let child = |tag| {
                        m.children()
                            .find(|c| c.has_tag_name(tag))
                            .and_then(|c| c.attribute("Ref"))
                            .map(str::to_string)
                    };
                    let glass = m.has_tag_name("PartModelGlass");
                    Some((child("Mesh")?, child("Material"), glass))
                })
                .collect()
        };
        for n in root.children().filter(|n| n.is_element()) {
            // `Modify="Patch"` entries change game data, not shapes.
            let (Some(id), None) = (n.attribute("Id"), n.attribute("Modify")) else {
                continue;
            };
            match n.tag_name().name() {
                "Texture" => {
                    if let Some(p) = path(n) {
                        self.textures.insert(id.into(), p);
                    }
                }
                "PbrMaterial" => {
                    let diffuse = n
                        .children()
                        .find(|c| c.has_tag_name("Diffuse"))
                        .and_then(|c| c.attribute("Ref"));
                    if let Some(d) = diffuse {
                        self.materials.insert(id.into(), d.into());
                    }
                }
                "SubPart" => {
                    let def = SubPartDef {
                        models: models(n),
                        atlases: atlases.clone(),
                    };
                    self.subparts.insert(id.into(), def);
                }
                "Part" => {
                    let subparts = n
                        .children()
                        .filter(|c| c.has_tag_name("SubParts"))
                        .flat_map(|s| s.children().filter(|c| c.has_tag_name("SubPart")))
                        .filter_map(|s| Some((s.attribute("Ref")?.to_string(), transform(s))))
                        .collect();
                    // The part's own models, outside its subparts.
                    let own = n
                        .children()
                        .filter(|c| c.has_tag_name("Components"))
                        .flat_map(models)
                        .collect();
                    let def = PartDef {
                        subparts,
                        own: SubPartDef {
                            models: own,
                            atlases: atlases.clone(),
                        },
                    };
                    self.parts.insert(id.into(), def);
                }
                _ => {}
            }
        }
    }

    /// The vehicle in `vehicle_xml` as meshes, textures and placements.
    pub fn build(&self, vehicle_xml: &str) -> Result<Model, String> {
        let doc = roxmltree::Document::parse(vehicle_xml).map_err(|e| e.to_string())?;
        let mut b = Builder {
            lib: self,
            model: Model::default(),
            meshes: HashMap::new(),
            textures: HashMap::new(),
            atlases: HashMap::new(),
        };
        for part in doc
            .descendants()
            .filter(|n| n.has_tag_name("RootPartRef") || n.has_tag_name("PartRef"))
        {
            let Some(id) = part.attribute("InstanceOf") else {
                continue;
            };
            let at = transform(part);
            let Some(def) = self.parts.get(id) else {
                b.model.missing.push((id.to_string(), at));
                continue;
            };
            b.add(&def.own, &at);
            // The subparts the vehicle lists, each taking the next placement
            // the part gives that subpart; all of them when it lists none.
            let listed: Vec<&str> = part
                .children()
                .filter(|c| c.has_tag_name("SubPartRef"))
                .filter_map(|c| c.attribute("InstanceOf"))
                .collect();
            let mut used = vec![false; def.subparts.len()];
            let picks: Vec<usize> = if listed.is_empty() {
                (0..def.subparts.len()).collect()
            } else {
                listed
                    .iter()
                    .filter_map(|want| {
                        let i = def
                            .subparts
                            .iter()
                            .enumerate()
                            .position(|(i, (s, _))| !used[i] && s == want)?;
                        used[i] = true;
                        Some(i)
                    })
                    .collect()
            };
            for i in picks {
                let (sub, place) = &def.subparts[i];
                if let Some(sdef) = self.subparts.get(sub) {
                    b.add(sdef, &mul(&at, place));
                }
            }
        }
        Ok(b.model)
    }
}

fn xml_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() {
            xml_files(&p, out);
        } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("xml")) {
            out.push(p);
        }
    }
}

/// An opened atlas: the parsed file and its meshes by name.
struct Atlas {
    gltf: gltf::Gltf,
    by_name: HashMap<String, usize>,
}

struct Builder<'a> {
    lib: &'a Library,
    model: Model,
    /// (atlas, mesh name) -> index in `model.meshes`
    meshes: HashMap<(PathBuf, String), usize>,
    /// texture id -> index in `model.textures`, `None` when unreadable
    textures: HashMap<String, Option<usize>>,
    atlases: HashMap<PathBuf, Option<Atlas>>,
}

impl Builder<'_> {
    fn add(&mut self, def: &SubPartDef, at: &Mat4) {
        for (mesh, material, glass) in &def.models {
            let Some(index) = self.mesh(&def.atlases, mesh) else {
                continue;
            };
            let texture = material
                .as_ref()
                .and_then(|m| self.lib.materials.get(m))
                .cloned()
                .and_then(|t| self.texture(&t));
            self.model.draws.push(Draw {
                mesh: index,
                texture,
                transform: *at,
                glass: *glass,
            });
        }
    }

    fn mesh(&mut self, atlases: &[PathBuf], name: &str) -> Option<usize> {
        for path in atlases {
            if let Some(&i) = self.meshes.get(&(path.clone(), name.to_string())) {
                return Some(i);
            }
            let atlas = self
                .atlases
                .entry(path.clone())
                .or_insert_with(|| open_atlas(path));
            let Some(atlas) = atlas else { continue };
            let Some(&mi) = atlas.by_name.get(name) else {
                continue;
            };
            let mesh = read_mesh(&atlas.gltf, mi)?;
            self.model.meshes.push(mesh);
            let i = self.model.meshes.len() - 1;
            self.meshes.insert((path.clone(), name.to_string()), i);
            return Some(i);
        }
        None
    }

    fn texture(&mut self, id: &str) -> Option<usize> {
        if let Some(t) = self.textures.get(id) {
            return *t;
        }
        let loaded = self.lib.textures.get(id).and_then(|p| read_ktx2(p));
        let index = loaded.map(|t| {
            self.model.textures.push(t);
            self.model.textures.len() - 1
        });
        self.textures.insert(id.to_string(), index);
        index
    }
}

fn open_atlas(path: &Path) -> Option<Atlas> {
    let bytes = std::fs::read(path).ok()?;
    let gltf = gltf::Gltf::from_slice(&bytes)
        .map_err(|e| tracing::warn!(error = %e, path = %path.display(), "unreadable mesh atlas"))
        .ok()?;
    let by_name = gltf
        .meshes()
        .filter_map(|m| Some((m.name()?.to_string(), m.index())))
        .collect();
    Some(Atlas { gltf, by_name })
}

fn read_mesh(gltf: &gltf::Gltf, index: usize) -> Option<Mesh> {
    let blob = gltf.blob.as_deref()?;
    let mut mesh = Mesh {
        positions: Vec::new(),
        normals: Vec::new(),
        uvs: Vec::new(),
        indices: Vec::new(),
    };
    for prim in gltf.meshes().nth(index)?.primitives() {
        let reader = prim.reader(|_| Some(blob));
        let base = mesh.positions.len() as u32;
        let positions: Vec<[f32; 3]> = reader.read_positions()?.collect();
        let n = positions.len();
        mesh.positions.extend(positions);
        match reader.read_normals() {
            Some(normals) => mesh.normals.extend(normals),
            None => mesh.normals.extend(std::iter::repeat_n([0., 1., 0.], n)),
        }
        match reader.read_tex_coords(0) {
            Some(uv) => mesh.uvs.extend(uv.into_f32()),
            None => mesh.uvs.extend(std::iter::repeat_n([0., 0.], n)),
        }
        match reader.read_indices() {
            Some(ix) => mesh.indices.extend(ix.into_u32().map(|i| i + base)),
            None => mesh.indices.extend(base..base + n as u32),
        }
    }
    Some(mesh)
}

/// The mip levels of a KTX2 file, out of their Zstandard wrapper.
fn read_ktx2(path: &Path) -> Option<Texture> {
    let bytes = std::fs::read(path).ok()?;
    let reader = ktx2::Reader::new(&bytes[..])
        .map_err(|e| tracing::warn!(error = ?e, path = %path.display(), "unreadable texture"))
        .ok()?;
    let header = reader.header();
    let unpack = |data: &[u8]| -> Option<Vec<u8>> {
        match header.supercompression_scheme {
            None => Some(data.to_vec()),
            Some(ktx2::SupercompressionScheme::Zstandard) => {
                let mut out = Vec::new();
                let mut decoder = ruzstd::decoding::StreamingDecoder::new(data).ok()?;
                std::io::Read::read_to_end(&mut decoder, &mut out).ok()?;
                Some(out)
            }
            Some(other) => {
                tracing::warn!(?other, path = %path.display(), "texture compression not supported");
                None
            }
        }
    };
    // A level that doesn't unpack ends the chain; the ones before it still
    // draw.
    let levels: Vec<Vec<u8>> = reader.levels().map_while(|l| unpack(l.data)).collect();
    if levels.is_empty() {
        return None;
    }
    Some(Texture {
        vk_format: header.format.map_or(0, |f| f.value()),
        width: header.pixel_width,
        height: header.pixel_height.max(1),
        levels,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transforms_compose_translation_then_rotation() {
        // A quarter turn about Z maps +X to +Y, then the translation applies.
        let m = trs(
            [1., 2., 3.],
            [0., 0., std::f32::consts::FRAC_PI_2],
            [1., 1., 1.],
        );
        let p = [1., 0., 0., 1.];
        let out: Vec<f32> = (0..4)
            .map(|r| (0..4).map(|c| m[c][r] * p[c]).sum())
            .collect();
        assert!((out[0] - 1.).abs() < 1e-5 && (out[1] - 3.).abs() < 1e-5);
        assert!((out[2] - 3.).abs() < 1e-5);
    }

    #[test]
    fn a_vehicle_finds_its_parts_subparts_and_missing_ones() {
        let assets = r#"<Assets>
          <PbrMaterial Id="Mat"><Diffuse Ref="Tex" /></PbrMaterial>
          <SubPart Id="Skin"><Components><PartModel Key="k"><Mesh Ref="SkinMesh" /><Material Ref="Mat" /></PartModel></Components></SubPart>
          <Part Id="Pod"><SubParts>
            <SubPart Key="a" Ref="Skin"><Transform><Position X="1" /></Transform></SubPart>
            <SubPart Key="b" Ref="Skin"><Transform><Position X="2" /></Transform></SubPart>
          </SubParts></Part>
          <Part Id="Pod" Modify="Patch" />
        </Assets>"#;
        let mut lib = Library::default();
        lib.read(&roxmltree::Document::parse(assets).unwrap(), Path::new("."));
        assert_eq!(lib.parts["Pod"].subparts.len(), 2);
        assert_eq!(lib.subparts["Skin"].models[0].0, "SkinMesh");
        assert!(!lib.subparts["Skin"].models[0].2, "not glass");
        assert_eq!(lib.materials["Mat"], "Tex");

        let vehicle = r#"<VehicleSaveData>
          <RootPartRef InstanceOf="Pod"><Transform><Position X="10" /></Transform>
            <SubPartRef InstanceOf="Skin" />
            <PartRef InstanceOf="FromAMod"><Transform><Position Y="5" /></Transform></PartRef>
          </RootPartRef></VehicleSaveData>"#;
        let model = lib.build(vehicle).unwrap();
        // No atlas here, so no draws; the mod's part is missing.
        assert!(model.draws.is_empty());
        assert_eq!(model.missing.len(), 1);
        assert_eq!(model.missing[0].0, "FromAMod");
        assert_eq!(model.missing[0].1[3][1], 5.);
    }
}
