//! Every material of the world, made from the textures painted in `textures.rs`.

use crate::shaders;
use crate::textures::{self, Surface};
use space3d::prelude::*;
use space3d::render::TextureSource;
use std::collections::HashMap;

/// What a piece of the world is made of.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Mat {
    Ground,
    FallenLeaf,
    Water,
    Bark,
    LeafA,
    LeafB,
    Fern,
    FieldFern,
    Shrub,
    Palm,
    BigLeaf,
    Grass,
    SeedHeads,
    Vine,
    Rock,
    Stone,
    Concrete,
    Metal,
    /// Glowing mushrooms.
    Glow,
    /// Lamps and embers, colored per vertex.
    Lamp,
}

/// Texture channels for a scanned plant. Retain the silhouette through
/// the custom coverage mips. The normal and roughness channels are linear.
struct LeafMaps {
    base: TextureSource,
    normal: ImageData,
    orm: ImageData,
}

/// The textures, painted off the frame.
pub struct Painted {
    bark: Surface,
    litter: Surface,
    rock: Surface,
    stone: Surface,
    concrete: Surface,
    plating: Surface,
    ripples: ImageData,
    leaf_a: TextureSource,
    leaf_b: TextureSource,
    fern: TextureSource,
    field_fern: LeafMaps,
    shrub: LeafMaps,
    palm: TextureSource,
    big_leaf: LeafMaps,
    grass: LeafMaps,
    seed_heads: TextureSource,
    vine: TextureSource,
}

/// Paints everything at `size` texels (surfaces) and half that (cut-outs).
pub fn paint(size: u32) -> Painted {
    let cut = (size / 2).max(256);
    macro_rules! plant {
        ($name:literal,$tint:expr) => {
            LeafMaps {
                base: textures::botanical(
                    include_bytes!(concat!("../assets/", $name, ".jpg")),
                    Some(include_bytes!(concat!("../assets/", $name, "_alpha.png"))),
                    size,
                    $tint,
                ),
                normal: textures::linear_map(include_bytes!(concat!("../assets/", $name, "_nor_gl.jpg")), size),
                orm: textures::linear_map(include_bytes!(concat!("../assets/", $name, "_arm.jpg")), cut),
            }
        };
    }
    Painted {
        bark: textures::trunk(size),
        litter: textures::forest_floor(size),
        rock: textures::rock(size),
        stone: textures::temple_stone(size),
        concrete: textures::ruin_concrete(),
        plating: textures::plating(size / 2),
        ripples: textures::ripples(size / 2),
        leaf_a: textures::botanical(
            include_bytes!("../assets/searsia.png"),
            None,
            cut,
            Vec3::new(0.87, 1.23, 0.94),
        ),
        field_fern: plant!("fern_02", Vec3::new(0.91, 1.12, 0.97)),
        shrub: plant!("shrub_02", Vec3::new(0.86, 1.14, 0.95)),
        leaf_b: textures::leaf_spray(cut, 23),
        fern: textures::fern(cut),
        palm: textures::palm(cut),
        big_leaf: plant!("calathea", Vec3::new(0.84, 1.02, 0.76)),
        seed_heads: textures::botanical(
            include_bytes!("../assets/bermuda_seed.png"),
            None,
            256,
            Vec3::new(1.14, 1.65, 0.99),
        ),
        grass: plant!("grass_bermuda_01", Vec3::new(0.9, 1.02, 0.82)),
        vine: textures::vine(cut / 2),
    }
}

pub struct Materials(HashMap<Mat, Material>);

impl Materials {
    pub fn get(&self, m: Mat) -> Material {
        self.0[&m].clone()
    }

    pub fn upload(assets: &mut RenderAssets, p: Painted) -> Self {
        let surface = |assets: &mut RenderAssets, s: Surface, normal: f32| {
            let base = assets.add_image(s.base);
            let n = assets.add_image_linear(s.normal);
            let orm = assets.add_image_linear(s.orm);
            Material::color(Vec4::ONE)
                .with_texture(base)
                .with_normal_map(n, normal)
                .with_orm_map(orm)
                .with_metallic_roughness(1.0, 1.0)
        };
        let ground_shader = assets.add_shader(CustomShader::new("jungle_ground", shaders::GROUND));
        let water_shader = assets.add_shader(CustomShader::new("jungle_water", shaders::WATER));
        let pulse = assets.add_shader(CustomShader::new("jungle_pulse", shaders::PULSE));
        // sway per metre from the root, flutter in metres, light through the leaf
        let canopy = assets.add_shader(CustomShader::new("jungle_canopy", shaders::foliage(0.035, 0.035, 0.30)));
        let plant = assets.add_shader(CustomShader::new("jungle_plant", shaders::foliage(0.45, 0.012, 0.34)));
        let hanging = assets.add_shader(CustomShader::new("jungle_vine", shaders::foliage(0.05, 0.02, 0.26)));
        let grass = assets.add_shader(CustomShader::new("jungle_grass", shaders::foliage(0.9, 0.01, 0.22)));

        let cut = |assets: &mut RenderAssets, t: TextureSource, shader, double: bool, tint: Vec3| {
            let h = assets.add_texture(t);
            let mut m = Material::color(tint.extend(1.0))
                .with_texture(h)
                .with_alpha_mask(0.45)
                .with_metallic_roughness(0.0, if double { 0.61 } else { 0.8 })
                .with_shader(shader);
            m.double_sided = double;
            m
        };

        let scan = |assets: &mut RenderAssets, leaf: LeafMaps, shader| {
            let normal = assets.add_image_linear(leaf.normal);
            let orm = assets.add_image_linear(leaf.orm);
            cut(assets, leaf.base, shader, true, Vec3::ONE)
                .with_normal_map(normal, 0.82)
                .with_orm_map(orm)
                .with_metallic_roughness(0.0, 1.0)
        };
        let mut all = HashMap::new();
        all.insert(
            Mat::FallenLeaf,
            Material::color(Vec4::ONE).with_metallic_roughness(0.0, 0.54),
        );
        let litter = surface(assets, p.litter, 1.05);
        all.insert(Mat::Ground, litter.with_shader(ground_shader));
        all.insert(Mat::Rock, surface(assets, p.rock, 0.9).with_shader(ground_shader));
        all.insert(Mat::Bark, surface(assets, p.bark, 0.85));
        all.insert(Mat::Stone, surface(assets, p.stone, 1.0));
        all.insert(Mat::Concrete, surface(assets, p.concrete, 1.0));
        all.insert(Mat::Metal, surface(assets, p.plating, 1.0));
        let ripples = assets.add_image_linear(p.ripples);
        all.insert(
            Mat::Water,
            Material::color(Vec4::new(0.012, 0.035, 0.022, 1.0))
                .with_metallic_roughness(0.0, 0.04)
                .with_normal_map(ripples, 0.35)
                .with_shader(water_shader),
        );
        let leaf_a = cut(assets, p.leaf_a, canopy, true, Vec3::ONE);
        let leaf_b = cut(assets, p.leaf_b, canopy, true, Vec3::new(0.85, 1.0, 0.75));
        all.insert(Mat::LeafA, leaf_a);
        all.insert(Mat::LeafB, leaf_b);
        all.insert(Mat::Fern, cut(assets, p.fern, plant, true, Vec3::ONE));
        all.insert(Mat::Palm, cut(assets, p.palm, plant, true, Vec3::ONE));
        all.insert(Mat::BigLeaf, scan(assets, p.big_leaf, plant));
        all.insert(Mat::Shrub, scan(assets, p.shrub, plant));
        all.insert(Mat::FieldFern, scan(assets, p.field_fern, plant));
        all.insert(Mat::SeedHeads, cut(assets, p.seed_heads, grass, true, Vec3::ONE));
        all.insert(Mat::Grass, scan(assets, p.grass, grass));
        all.insert(Mat::Vine, cut(assets, p.vine, hanging, true, Vec3::ONE));
        all.insert(
            Mat::Glow,
            Material::unlit(Vec4::new(0.35, 3.2, 2.4, 1.0)).with_shader(pulse),
        );
        all.insert(
            Mat::Lamp,
            Material::unlit(Vec4::new(5.0, 5.0, 5.0, 1.0)).with_shader(pulse),
        );
        Self(all)
    }
}
