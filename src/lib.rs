use std::sync::Mutex;

use bevy::asset::RenderAssetUsages;
use bevy::image::{ImageAddressMode, ImageSampler, ImageSamplerDescriptor};
use bevy::mesh::PrimitiveTopology;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy::sprite_render::AlphaMode2d;
use bevy::tasks::prelude::*;
use rand::prelude::*;
use wasm_bindgen::prelude::*;
use wgpu::util::DeviceExt;

const VIEWPORT_RATIO: UVec2 = uvec2(16, 9);
const VIEW_SIZE: Vec2 = vec2(64.0, 36.0);
const FIELD_SIZE: UVec2 = uvec2(64 * 16, 64 * 9);
const FIELD_WIDTH: usize = FIELD_SIZE.x as usize;
const FIELD_HEIGHT: usize = FIELD_SIZE.y as usize;
const FIELD_VIEW_SIZE: Vec2 = vec2(48.0, 36.0);
const FIELD_GENERATION_STEPS: usize = 1024;
const RESOURCE_COLORS: [Color; 4] = [
    Color::hsv(160.0, 0.6, 0.8),
    Color::hsv(60.0, 0.6, 0.8),
    Color::hsv(220.0, 0.6, 0.8),
    Color::hsv(320.0, 0.6, 0.8),
];
const PLAYER_RADIUS: f32 = 1.0;
const PLAYER_RESOLUTION: u32 = 32;
const PLAYER_THETA: f32 = std::f32::consts::PI / PLAYER_RESOLUTION as f32;

#[wasm_bindgen]
pub fn app() {
    App::new()
        .add_plugins(DefaultPlugins.set(WindowPlugin {
            primary_window: Some(Window {
                canvas: Some(String::from("#app")),
                ..default()
            }),
            ..default()
        }))
        .add_systems(Startup, setup)
        .add_systems(
            Update,
            update_camera.run_if(on_message::<bevy::window::WindowResized>),
        )
        .add_systems(
            Update,
            update_loading_screen.run_if(in_state(State::Loading)),
        )
        .add_systems(Update, fetch_field.run_if(in_state(State::Loading)))
        .add_systems(OnEnter(State::Title), setup_title_screen)
        .add_systems(Update, update_title_screen.run_if(in_state(State::Title)))
        .add_systems(OnEnter(State::Running), start)
        .add_systems(Update, update_direction.run_if(on_message::<CursorMoved>))
        .add_systems(Update, command.run_if(in_state(State::Running)))
        .add_systems(Update, move_player.in_set(Running))
        .configure_sets(
            Update,
            Running.run_if(in_state(State::Running)).after(command),
        )
        .insert_state(State::Loading)
        .run();
}

#[derive(Resource)]
struct RandomSource(StdRng);

#[cfg(target_family = "wasm")]
fn seed() -> [u8; 32] {
    #[wasm_bindgen]
    extern "C" {
        #[wasm_bindgen(js_namespace = Math)]
        fn random() -> f64;
    }

    std::array::from_fn(|_| (random() * 256.0).floor() as u8)
}

#[cfg(not(target_family = "wasm"))]
fn seed() -> [u8; 32] {
    rand::random()
}

#[derive(Clone, PartialEq, Eq, Hash, Debug, States)]
enum State {
    Loading,
    Title,
    Running,
    Result,
}

#[derive(Resource)]
struct AssetHandles {
    font: Handle<Font>,
    resource_colors: [Handle<ColorMaterial>; 4],
    default_color: Handle<ColorMaterial>,
    backdrop: Handle<Mesh>,
    backdrop_color: Handle<ColorMaterial>,
    loading_circle: Handle<Mesh>,
    player_inner_triangle: Handle<Mesh>,
    player_outer_triangle: Handle<Mesh>,
}

#[derive(Component)]
struct LoadingCircle;

#[derive(Component)]
struct Title;

static FIELD: Mutex<Option<Field>> = Mutex::new(None);

#[derive(Resource)]
struct Field(Vec<u8>);

#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
struct Running;

#[derive(Component)]
struct PlayerTriangle(Triangle, f32);

enum Triangle {
    Inner,
    Outer,
}

#[derive(Resource)]
struct PlayerDirection(Vec2);

#[derive(Resource)]
struct PlayerSpeed(f32);

#[derive(Resource)]
struct PlayerDisplacement(Vec2);

#[derive(Resource)]
struct PlayerPosition(Vec2);

#[derive(Component)]
struct Enemy {
    radius: f32,
    health: u32,
    reward: f32,
}

fn setup(
    mut commands: Commands,
    window: Single<&Window>,
    asset_server: Res<AssetServer>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<ColorMaterial>>,
) {
    commands.spawn((
        Camera2d,
        Camera {
            viewport: Some(calculate_viewport(&window)),
            ..default()
        },
        Projection::Orthographic(OrthographicProjection {
            scaling_mode: bevy::camera::ScalingMode::Fixed {
                width: VIEW_SIZE.x,
                height: VIEW_SIZE.y,
            },
            ..OrthographicProjection::default_2d()
        }),
    ));

    let mut rng = StdRng::from_seed(seed());
    let initial_values = (0..FIELD_HEIGHT * FIELD_WIDTH)
        .map(|_| rng.random())
        .collect();
    AsyncComputeTaskPool::get()
        .spawn(generate_field(initial_values))
        .detach();
    commands.insert_resource(RandomSource(StdRng::from_seed(seed())));

    let sin_theta = PLAYER_THETA.sin();

    let asset_handles = AssetHandles {
        font: asset_server.load("Ubuntu-Regular.ttf"),
        resource_colors: RESOURCE_COLORS.map(|color| materials.add(color)),
        default_color: materials.add(ColorMaterial {
            color: Color::WHITE,
            alpha_mode: AlphaMode2d::Blend,
            ..default()
        }),
        backdrop: meshes.add(Rectangle::from_size(VIEW_SIZE)),
        backdrop_color: materials.add(Color::hsva(0.0, 0.0, 0.0, 0.8)),
        loading_circle: {
            let outer_radius = 5.0;
            let inner_radius = 4.0;
            let resolution = 32;
            let mut positions = Vec::new();
            let mut colors = Vec::new();
            for i in 0..=resolution {
                let theta = std::f32::consts::TAU * i as f32 / resolution as f32;
                let opacity = (resolution - i) as f32 / resolution as f32;
                let (sin_theta, cos_theta) = theta.sin_cos();
                positions.push([outer_radius * cos_theta, outer_radius * sin_theta, 0.0]);
                colors.push([1.0, 1.0, 1.0, opacity]);
                positions.push([inner_radius * cos_theta, inner_radius * sin_theta, 0.0]);
                colors.push([1.0, 1.0, 1.0, opacity]);
            }
            meshes.add(
                Mesh::new(
                    PrimitiveTopology::TriangleStrip,
                    RenderAssetUsages::RENDER_WORLD,
                )
                .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
                .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, colors),
            )
        },
        player_inner_triangle: meshes.add(Triangle2d::new(
            Vec2::new(0.0, 0.0),
            Vec2::new(-PLAYER_RADIUS, -PLAYER_RADIUS * sin_theta),
            Vec2::new(-PLAYER_RADIUS, PLAYER_RADIUS * sin_theta),
        )),
        player_outer_triangle: meshes.add(Triangle2d::new(
            Vec2::new(-PLAYER_RADIUS, 0.0),
            Vec2::new(0.0, -PLAYER_RADIUS * sin_theta),
            Vec2::new(0.0, PLAYER_RADIUS * sin_theta),
        )),
    };

    commands.spawn((
        LoadingCircle,
        Mesh2d(asset_handles.loading_circle.clone()),
        MeshMaterial2d(asset_handles.default_color.clone()),
        Transform::from_xyz(0.0, 0.0, 2.0),
    ));

    commands.spawn((
        Title,
        Mesh2d(asset_handles.backdrop.clone()),
        MeshMaterial2d(asset_handles.backdrop_color.clone()),
        Transform::from_xyz(0.0, 0.0, 1.0),
    ));

    commands.insert_resource(asset_handles);
}

fn update_camera(mut camera: Single<&mut Camera>, window: Single<&Window>) {
    camera.viewport = Some(calculate_viewport(&window));
}

fn calculate_viewport(window: &Window) -> bevy::camera::Viewport {
    let window_size = window.physical_size();
    let UVec2 { x, y } = window_size / VIEWPORT_RATIO;
    let size = VIEWPORT_RATIO * u32::min(x, y);
    let position = (window_size - size) / 2;
    bevy::camera::Viewport {
        physical_position: position,
        physical_size: size,
        ..default()
    }
}

async fn generate_field(initial_values: Vec<[f32; 4]>) {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::PRIMARY,
        flags: wgpu::InstanceFlags::default(),
        memory_budget_thresholds: wgpu::MemoryBudgetThresholds::default(),
        backend_options: wgpu::BackendOptions::default(),
        display: None,
    });
    let adapter = instance
        .request_adapter(&wgpu::RequestAdapterOptions::default())
        .await
        .unwrap();
    let (device, queue) = adapter
        .request_device(&wgpu::DeviceDescriptor::default())
        .await
        .unwrap();
    let module = device.create_shader_module(wgpu::include_wgsl!("generate_field.wgsl"));
    let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: None,
        layout: None,
        module: &module,
        entry_point: None,
        compilation_options: wgpu::PipelineCompilationOptions::default(),
        cache: None,
    });
    let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: None,
        contents: bytemuck::cast_slice(&initial_values),
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
    });
    let buffers = [
        &buffer,
        &device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: buffer.size(),
            usage: wgpu::BufferUsages::STORAGE,
            mapped_at_creation: false,
        }),
    ];
    let bind_groups: [_; 2] = std::array::from_fn(|parity| {
        let entries: [_; 2] = std::array::from_fn(|binding| wgpu::BindGroupEntry {
            binding: binding as u32,
            resource: buffers[parity ^ binding].as_entire_binding(),
        });
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &pipeline.get_bind_group_layout(0),
            entries: &entries,
        })
    });
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    {
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor::default());
        pass.set_pipeline(&pipeline);
        for _ in 0..FIELD_GENERATION_STEPS {
            for bind_group in &bind_groups {
                pass.set_bind_group(0, bind_group, &[]);
                pass.dispatch_workgroups(FIELD_SIZE.x / 16, FIELD_SIZE.y / 16, 1);
            }
        }
    }
    let staging_buffer = device.create_buffer(&wgpu::wgt::BufferDescriptor {
        label: None,
        size: buffer.size(),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    encoder.copy_buffer_to_buffer(&buffer, 0, &staging_buffer, 0, buffer.size());
    let (tx, rx) = tokio::sync::oneshot::channel();
    encoder.map_buffer_on_submit(&staging_buffer, wgpu::MapMode::Read, .., |result| {
        tx.send(result).unwrap();
    });
    queue.submit([encoder.finish()]);
    device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    rx.await.unwrap().unwrap();
    let values = staging_buffer.get_mapped_range(..).unwrap();
    let values: &[[f32; 4]] = bytemuck::cast_slice(&values);
    let field = values
        .iter()
        .map(|cell| {
            let max = cell.iter().copied().fold(f32::NAN, f32::max);
            cell.iter().position(|&value| value == max).unwrap_or(0) as u8
        })
        .collect();
    *FIELD.lock().unwrap() = Some(Field(field));
}

fn update_loading_screen(
    mut loading_circle: Single<&mut Transform, With<LoadingCircle>>,
    time: Res<Time>,
) {
    loading_circle.rotation *= Quat::from_rotation_z(-std::f32::consts::TAU * time.delta_secs());
}

fn fetch_field(mut commands: Commands) {
    let field = match FIELD.try_lock() {
        Ok(ref mut message) => message.take(),
        Err(_) => return,
    };
    let Some(field) = field else {
        return;
    };
    commands.despawn_all::<With<LoadingCircle>>();
    commands.insert_resource(field);
    commands.set_state(State::Title);
}

fn setup_title_screen(
    mut commands: Commands,
    mut images: ResMut<Assets<Image>>,
    asset_handles: Res<AssetHandles>,
    field: Res<Field>,
) {
    let mut field_image_data = Vec::new();
    for &cell in &field.0 {
        field_image_data.extend(RESOURCE_COLORS[cell as usize].to_linear().to_u8_array());
    }
    let mut field_image = Image::new(
        Extent3d {
            height: FIELD_SIZE.y,
            width: FIELD_SIZE.x,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        field_image_data,
        TextureFormat::Rgba8Unorm,
        RenderAssetUsages::RENDER_WORLD,
    );
    let mut field_image_sampler_descriptor = ImageSamplerDescriptor::nearest();
    field_image_sampler_descriptor.set_address_mode(ImageAddressMode::Repeat);
    field_image.sampler = ImageSampler::Descriptor(field_image_sampler_descriptor);
    let mut field_sprite = Sprite::from_image(images.add(field_image));
    field_sprite.rect = Some(Rect::from_center_size(Vec2::ZERO, FIELD_VIEW_SIZE));
    commands.spawn((field_sprite, Transform::from_xyz(0.0, 0.0, -1.0)));

    let cos_theta = PLAYER_THETA.cos();
    for i in 0..PLAYER_RESOLUTION {
        let inner_angle = (2 * i) as f32 * PLAYER_THETA;
        let inner_rotation = Quat::from_rotation_z(inner_angle);
        let inner_translation = PLAYER_RADIUS * Vec2::from_angle(inner_angle);
        commands.spawn((
            PlayerTriangle(Triangle::Inner, cos_theta),
            Mesh2d(asset_handles.player_inner_triangle.clone()),
            MeshMaterial2d(asset_handles.default_color.clone()),
            Transform {
                scale: Vec3::new(1.0, 0.0, 1.0),
                rotation: inner_rotation,
                translation: inner_translation.extend(0.0),
            },
        ));

        let outer_angle = (2 * i + 1) as f32 * PLAYER_THETA;
        let outer_rotation = Quat::from_rotation_z(outer_angle);
        let outer_translation = PLAYER_RADIUS * cos_theta * Vec2::from_angle(outer_angle);
        commands.spawn((
            PlayerTriangle(Triangle::Outer, cos_theta),
            Mesh2d(asset_handles.player_outer_triangle.clone()),
            MeshMaterial2d(asset_handles.default_color.clone()),
            Transform {
                scale: Vec3::new(cos_theta, 1.0, 1.0),
                rotation: outer_rotation,
                translation: outer_translation.extend(0.0),
            },
        ));
    }

    commands.spawn((
        Title,
        Text2d(String::from("Click anywhere to start")),
        TextFont {
            font: FontSource::Handle(asset_handles.font.clone()),
            font_size: FontSize::from(64.0),
            ..default()
        },
        Transform {
            translation: Vec2::ZERO.extend(2.0),
            rotation: Quat::IDENTITY,
            scale: Vec2::splat(1.0 / 16.0).extend(1.0),
        },
    ));
}

fn update_title_screen(
    mut mouse_button_inputs: MessageReader<bevy::input::mouse::MouseButtonInput>,
    mut next_state: ResMut<NextState<State>>,
) {
    for input in mouse_button_inputs.read() {
        if input.button == MouseButton::Left && input.state == bevy::input::ButtonState::Released {
            next_state.set(State::Running);
        }
    }
}

fn start(
    mut commands: Commands,
    window: Single<&Window>,
    camera: Single<(&Camera, &GlobalTransform)>,
) {
    commands.despawn_all::<With<Title>>();
    let direction = calculate_direction(*window, *camera).unwrap_or(Vec2::X);
    commands.insert_resource(PlayerDirection(direction));
    commands.insert_resource(PlayerSpeed(10.0));
    commands.insert_resource(PlayerDisplacement(Vec2::ZERO));
    commands.insert_resource(PlayerPosition(Vec2::ZERO));
}

fn update_direction(
    If(mut player_direction): If<ResMut<PlayerDirection>>,
    window: Single<&Window>,
    camera: Single<(&Camera, &GlobalTransform)>,
) {
    if let Some(direction) = calculate_direction(*window, *camera) {
        player_direction.0 = direction;
    }
}

fn calculate_direction(window: &Window, camera: (&Camera, &GlobalTransform)) -> Option<Vec2> {
    let cursor = window.cursor_position()?;
    let cursor = camera.0.viewport_to_world_2d(camera.1, cursor).ok()?;
    cursor.try_normalize()
}

fn command(
    mut keyboard_inputs: MessageReader<bevy::input::keyboard::KeyboardInput>,
    mut player_displacement: ResMut<PlayerDisplacement>,
    player_direction: Res<PlayerDirection>,
    player_speed: Res<PlayerSpeed>,
    time: Res<Time>,
) {
    let mut displacement = player_direction.0 * player_speed.0 * time.delta_secs();
    for input in keyboard_inputs.read() {
        if input.key_code == KeyCode::KeyF && input.state == bevy::input::ButtonState::Pressed {
            displacement += 4.0 * player_direction.0;
        }
    }
    player_displacement.0 = displacement;
}

fn move_player(
    mut player_position: ResMut<PlayerPosition>,
    mut background: Single<&mut Sprite>,
    player_displacement: Res<PlayerDisplacement>,
    field: Res<Field>,
) {
    let pos_float = player_position.0 + player_displacement.0;
    let pos_int = pos_float.as_ivec2();
    let field_size = FIELD_SIZE.as_ivec2();
    let q = pos_int.div_euclid(field_size) * field_size;
    player_position.0 = pos_float - q.as_vec2();
    let IVec2 { x: column, y: row } = pos_int - q;
    let row = (-row).rem_euclid(FIELD_HEIGHT as i32);
    let cell = field.0[row as usize * FIELD_WIDTH + column as usize];
    background.rect = Some(Rect::from_center_size(
        Vec2 {
            x: player_position.0.x,
            y: -player_position.0.y,
        },
        FIELD_VIEW_SIZE,
    ));
}
