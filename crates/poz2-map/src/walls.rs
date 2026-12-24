//! Retail wall pieces (`AttribArchive.sga`, 4.0.24336.0): what stops a soldier on foot.
//!
//! Every `attrib/ebps/environment/**` and `attrib/ebps/gameplay/**` blueprint that carries
//! `wall_ext` or `vaultable_ext` together with `impass_ext/land = true` is a wall piece:
//! a fence, a wall, a gate, a post, a trench wall, a sandbag row, a rubble pile. Ground
//! units path around it. Infantry may hop the 69 pieces that also carry `vaultable_ext`
//! (low fences and walls); the other 223 (tall fences, masonry walls, gates, retaining
//! walls) always stop them. Vehicles drive through what their crush class allows
//! ([`crate::crush`]).
//!
//! The footprint is the blueprint's own `entity_blueprint_ext/simbox/scale` (half extents:
//! `x` along the piece, `z` across it), so a gate post is a post and not a 5 m wall.
//! `poz2-sim/src/m60_sim_tests.rs::live_m60_wall_table_matches_the_archive` checks every
//! row against the installed game.

/// One retail wall piece.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RetailWallProp {
    pub stem: &'static str,
    /// Half length along the piece (m): `simbox/scale/x`.
    pub half_len: f32,
    /// Half thickness across the piece (m): `simbox/scale/z`.
    pub half_depth: f32,
    /// Half height (m): `simbox/scale/y`.
    pub half_height: f32,
    /// The blueprint carries `vaultable_ext`: infantry can hop it.
    pub vaultable: bool,
}

/// `(stem, half_len, half_depth, half_height, vaultable)`, sorted by stem.
pub const RETAIL_WALL_PROPS: &[(&str, f32, f32, f32, bool)] = &[
    ("1x3_heavy_cover_medium_crush", 1.5, 0.5, 0.5, true),
    ("1x3_light_cover_light_crush", 1.5, 0.5, 0.5, true),
    ("1x3_sight_shot_blocking_light_crush", 1.5, 0.5, 1.5, false),
    ("1x3_sight_shot_blocking_medium_crush", 1.5, 0.5, 1.5, false),
    ("2x2_heavy_cover_trenchwall", 1.0, 1.0, 0.5, true),
    ("barbedwire_fence_l_01", 3.133, 0.12, 0.741, true),
    ("barbedwire_fence_s_01", 2.693, 0.149, 0.816, true),
    ("barbedwire_fence_s_02", 1.654, 0.512, 1.029, false),
    ("barbedwire_fencepost_01", 0.174, 0.196, 0.876, false),
    ("barmaley_fountain_wall_01", 2.55, 0.62, 1.526, true),
    ("barmaley_fountain_wall_02", 2.59, 0.645, 1.526, true),
    ("blast_furnace", 2.6, 2.6, 12.7, false),
    ("boulder_cover_01", 2.0, 0.62, 0.9, true),
    ("boulder_cover_02", 2.258, 1.4, 0.967, true),
    ("branch_trench_wall", 2.13, 0.981, 1.6, true),
    ("branch_wall_section", 1.108, 1.101, 1.719, false),
    ("brick_m_01", 2.3, 0.27, 1.73, true),
    ("brick_m_02", 2.3, 0.27, 1.73, true),
    ("brick_m_post", 0.64, 0.62, 3.17, false),
    ("brick_rubble_pile", 2.636, 0.778, 0.626, true),
    ("brick_rubble_wall_piece_01", 2.348, 0.296, 4.332, false),
    ("brick_rubble_wall_piece_02", 2.472, 0.365, 4.115, false),
    ("brick_rubble_wall_piece_03", 1.786, 0.317, 3.726, false),
    ("brick_rubble_wall_piece_04", 2.528, 0.295, 4.041, false),
    ("brick_s_01", 2.3, 0.2, 1.5, true),
    ("brick_s_02", 2.3, 0.2, 1.5, true),
    ("brick_stack_l_01", 0.811, 0.883, 1.105, false),
    ("brick_stack_l_02", 1.003, 1.002, 0.6, false),
    ("brickbuildingwall_01", 2.0, 0.8, 2.3, false),
    ("brickwall_l_01", 0.991, 0.274, 2.458, false),
    ("bridge_moltke_dwarfs_statue", 0.81, 0.68, 3.22, false),
    (
        "bridge_moltke_griffin_statue_column",
        1.183,
        0.677,
        2.326,
        false,
    ),
    ("bridge_moltke_railings", 2.0, 0.209, 0.808, false),
    ("bridge_moltke_wall", 2.0, 0.209, 0.802, false),
    (
        "bridge_short_span_wooden_w_iron_banding_wall01",
        1.5,
        0.13,
        0.714,
        false,
    ),
    ("bridge_wood_angle", 1.643, 0.831, 0.759, false),
    ("building_ruinedwall_01", 1.35, 0.2, 2.579, false),
    ("building_ruinedwall_05", 3.53, 0.32, 0.76, true),
    ("canal_retaining_wall_01", 3.0, 1.77, 4.082, false),
    ("canal_rough_stone", 3.0, 1.09, 4.09, false),
    ("castle_m_brick", 1.5, 0.82, 3.0, false),
    ("castle_pillar", 0.515, 1.275, 9.27, false),
    ("castle_t_wall_01", 0.756, 0.73, 1.81, false),
    ("castle_wall", 2.353, 0.584, 1.023, true),
    ("castle_wall_01", 3.0, 1.353, 5.7, false),
    ("castle_wall_02", 1.375, 0.544, 0.939, true),
    ("castle_wall_turret", 0.75, 0.351, 1.5, false),
    ("catwalk_walkable", 0.51, 1.481, 3.0, false),
    ("catwalk_walkable_corner", 1.113, 1.113, 3.481, false),
    ("catwalk_walkable_platform", 2.078, 2.26, 3.474, false),
    ("cement_block", 0.993, 1.48, 2.306, false),
    ("cement_industrial_pillar", 0.715, 0.74, 5.305, false),
    ("coal_elevator_01", 1.15, 1.16, 6.093, false),
    ("coal_elevator_02", 1.22, 1.18, 4.592, false),
    ("coal_elevator_03", 6.589, 1.204, 4.171, false),
    ("concrete_bunker_01", 0.515, 1.076, 9.944, false),
    ("concrete_bunker_02", 11.779, 7.017, 7.0, false),
    ("concrete_door_01", 6.553, 2.891, 4.973, false),
    ("concrete_l_04", 2.092, 0.177, 2.611, false),
    ("concrete_m_01", 2.174, 0.211, 2.964, false),
    ("concrete_m_02", 2.258, 0.217, 1.357, false),
    ("concrete_m_03", 2.255, 0.23, 3.172, false),
    ("concrete_m_04", 2.098, 0.164, 2.002, true),
    ("concrete_m_post_01", 0.114, 0.534, 3.004, false),
    ("concrete_pillar", 1.1, 1.3, 8.5, false),
    ("concrete_support_01", 2.96, 1.402, 3.547, false),
    ("concrete_wired_01", 0.18, 0.19, 5.998, false),
    ("console_interactive", 1.619, 0.567, 0.808, false),
    ("container_l_01", 4.25, 1.998, 2.382, false),
    ("contruction_barrier", 1.076, 0.622, 0.706, false),
    ("conveyor_belt_01", 1.82, 0.855, 4.0, false),
    ("courtyard_gate_l", 1.2, 1.005, 3.7, false),
    ("courtyard_gate_r", 1.2, 0.903, 3.463, false),
    ("curved_cement", 3.278, 1.241, 5.739, false),
    ("dust_collector_01", 1.455, 1.455, 8.0, false),
    ("electric_console_l_01", 1.619, 0.567, 0.808, false),
    ("electricalbox_l_01", 1.131, 1.052, 2.091, false),
    ("factory_frame_03", 0.44, 0.31, 7.5, false),
    ("fallen_catwalk_l_01", 5.4, 0.75, 1.0, false),
    ("fancy_gate_m_01", 1.038, 0.3, 2.585, false),
    ("farmfence_01", 1.525, 0.177, 0.981, true),
    ("farmfence_02", 1.526, 0.177, 0.981, true),
    ("farmfence_post_01", 0.097, 0.146, 0.825, false),
    ("fence_01", 0.789, 0.128, 0.784, true),
    ("fence_gate_01", 1.077, 0.197, 0.533, true),
    ("fence_long_01", 1.599, 0.118, 0.784, true),
    ("fence_long_02", 1.546, 0.148, 0.784, true),
    ("fence_long_low_01", 1.554, 0.224, 0.847, true),
    ("fence_long_low_02", 1.556, 0.171, 0.821, true),
    ("fence_long_low_gate", 1.567, 0.189, 1.043, true),
    ("fence_long_low_post", 0.088, 0.076, 0.735, true),
    ("fence_tall_01", 1.546, 0.268, 1.66, false),
    ("fence_tall_02", 1.555, 0.405, 1.632, false),
    ("fence_tall_gate", 1.682, 0.242, 1.741, false),
    ("fence_tall_post", 0.148, 0.162, 1.765, false),
    ("fence_wall_01", 1.756, 0.223, 1.53, false),
    ("fieldfence_01", 1.851, 0.128, 0.774, true),
    ("fieldfence_gate_01", 2.0, 0.11, 0.899, true),
    ("fieldfence_gate_02", 1.9, 0.09, 0.889, true),
    ("fieldfence_gate_post_01", 0.317, 0.304, 0.851, false),
    ("fieldfence_post_01", 0.096, 0.108, 0.768, false),
    ("fortress_arch_left_l_01", 0.539, 0.504, 2.32, false),
    ("fortress_arch_right_l_01", 0.547, 0.589, 2.356, false),
    ("fortress_large_iron_gate", 3.511, 1.147, 2.867, false),
    ("fortress_main_gate_left", 0.687, 0.758, 3.913, false),
    ("fortress_main_gate_right", 0.656, 0.788, 5.076, false),
    ("fortress_support_wall", 3.01, 0.98, 3.386, false),
    ("fortress_wall_test_sp", 1.923, 0.536, 2.323, false),
    ("fuel_container_l_01", 2.937, 1.392, 1.593, false),
    ("fuel_container_l_02", 1.2, 1.2, 4.47, false),
    ("gantry_l_01", 1.892, 0.481, 3.238, false),
    ("gas_cleaner_tower_01", 1.45, 1.45, 8.0, false),
    ("generator_interactive", 2.3, 2.5, 2.37, false),
    ("generator_l_01", 2.3, 2.5, 2.37, false),
    ("hangar_door_bevel", 0.122, 2.852, 5.42, false),
    ("hangar_door_section", 0.12, 2.853, 5.42, false),
    ("hangar_door_small_01", 0.546, 12.036, 5.35, false),
    ("hangar_frame_01", 0.8, 2.2, 5.5, false),
    ("hangar_front_01", 0.698, 2.15, 9.628, false),
    ("hangar_sliding_door", 0.12, 3.5, 5.379, false),
    ("hangar_wall_01", 4.985, 0.096, 5.0, false),
    ("hangar_wall_beams_01", 0.287, 0.179, 5.187, false),
    ("harbour_crane_01", 2.85, 2.85, 5.0, false),
    ("harbour_crane_02", 2.85, 2.85, 3.0, false),
    ("harbour_l_01", 3.0, 1.07, 4.1, false),
    ("harbour_pilon_l_01", 0.347, 0.375, 3.964, false),
    ("harbour_pilon_m_01", 0.341, 0.346, 1.714, false),
    ("harbour_tie_iron_01", 0.475, 0.37, 1.851, false),
    ("high_plain_l_01", 1.923, 0.536, 2.323, false),
    ("high_plain_l_post_01", 0.805, 0.801, 3.44, false),
    ("house_construction_log_pile", 0.95, 0.948, 0.631, false),
    ("iron_cement_fence", 1.87, 0.08, 0.58, true),
    ("iron_fence_m_01", 1.84, 0.05, 0.58, true),
    ("iron_fence_s_01", 1.119, 0.124, 0.54, true),
    ("iron_gate_l_01", 1.945, 0.23, 1.739, false),
    ("iron_gate_s_01", 0.95, 0.23, 1.739, false),
    ("iron_girder_i_01", 0.49, 0.49, 4.0, false),
    ("iron_girder_l_01", 0.49, 0.49, 4.0, false),
    ("iron_pipes_i_01", 0.773, 1.171, 5.018, false),
    ("iron_pipes_l_01", 0.84, 0.949, 5.311, false),
    ("iron_pipes_s_01", 0.8, 1.0, 6.443, false),
    ("iron_pipes_t_01", 1.0, 1.015, 5.0, false),
    ("ironpost_m_01", 1.101, 0.144, 1.914, false),
    ("large_iron_gate_01", 2.965, 0.508, 2.502, false),
    ("large_pipe", 6.762, 0.9, 1.533, false),
    ("large_pipe_corner", 0.9, 0.9, 1.456, false),
    ("large_pipe_end", 0.984, 0.9, 1.494, false),
    ("large_pipe_walkable", 6.741, 0.9, 3.4, false),
    ("large_pipe_walkable_corner", 0.9, 0.9, 3.11, false),
    ("large_pipe_walkable_end", 1.1, 0.9, 3.13, false),
    ("large_pipe_walkable_ramp", 2.6, 0.9, 3.11, false),
    ("large_pipe_walkable_stairs", 0.527, 2.628, 2.0, false),
    ("log_01", 2.65, 0.36, 0.45, true),
    ("logstack_l_01", 3.8, 4.0, 2.064, false),
    ("logstack_m_01", 3.0, 1.4, 2.629, false),
    ("logstack_m_02", 3.04, 1.483, 0.906, false),
    ("low_brick_wall_01", 2.353, 0.584, 1.023, true),
    ("low_brick_wall_02", 1.345, 0.544, 0.764, true),
    ("lumber_m_01", 0.63, 2.2, 0.6, false),
    ("lumber_s_01", 0.996, 0.737, 0.876, false),
    ("metal_exhaustchimney_01", 0.915, 0.503, 1.25, false),
    ("metal_fan_01", 1.569, 0.623, 1.577, false),
    ("metal_pipeend_l_01", 1.579, 0.855, 1.577, false),
    ("metal_staircase_01", 2.7, 0.58, 2.906, false),
    ("metal_tank_staircase", 0.96, 1.16, 0.93, false),
    ("metal_tunneldoors_l_01", 1.27, 0.498, 2.3, false),
    ("metalpanel_concrete_m_02", 2.3, 0.42, 2.2, false),
    ("old_wood_fence", 1.546, 0.148, 0.784, true),
    (
        "old_world_low_horizontal_fence_01",
        1.559,
        0.237,
        1.071,
        true,
    ),
    (
        "old_world_low_horizontal_fence_02",
        1.547,
        0.328,
        1.049,
        true,
    ),
    (
        "old_world_low_horizontal_fence_gate",
        1.667,
        0.145,
        1.038,
        true,
    ),
    (
        "old_world_low_horizontal_fence_post",
        0.12,
        0.121,
        1.035,
        true,
    ),
    ("pier_wood_destroyed_01", 2.0, 7.5, 3.239, false),
    ("pipe_valve_01", 0.72, 0.25, 1.1, false),
    ("pipes_l_01", 0.35, 0.35, 3.437, false),
    ("pipes_l_02", 0.523, 0.527, 3.437, false),
    ("pipes_l_03", 0.329, 0.369, 3.515, false),
    ("pipes_l_04", 0.35, 0.35, 3.939, false),
    ("pipes_l_05", 0.35, 0.35, 5.0, false),
    ("plain_low_01", 1.0, 0.2, 1.48, true),
    ("plain_s_01", 1.0, 0.11, 1.25, false),
    ("plaster_post_01", 0.954, 0.863, 3.873, false),
    ("plaster_post_02", 0.905, 0.929, 4.009, false),
    ("plaster_post_03", 0.64, 0.62, 3.17, false),
    ("port_facility_walls_01", 3.45, 1.75, 5.0, false),
    ("power_plant_transistors", 1.586, 0.847, 3.093, false),
    ("poznan_iron_gate", 1.755, 0.294, 1.931, false),
    ("poznan_l_brick", 3.0, 1.0, 5.5, false),
    ("poznan_m_brick", 1.556, 0.82, 3.0, false),
    ("poznan_s_brick", 0.75, 0.351, 1.5, true),
    ("poznan_s_brick_no_vault", 0.75, 0.351, 1.5, false),
    ("poznan_support_01", 3.0, 1.103, 3.5, false),
    ("raised_platform", 1.424, 1.345, 1.66, false),
    ("rough_m_01", 2.007, 0.613, 0.946, true),
    ("rough_m_gate_01", 2.056, 0.796, 1.037, false),
    ("rough_m_gate_post_01", 0.7, 0.681, 1.152, false),
    ("rough_stone_retaining_wall", 3.513, 1.444, 4.275, false),
    ("rubble_01", 1.976, 0.294, 0.537, true),
    ("rubble_urbanbuilding_vaultable", 3.174, 0.53, 0.723, true),
    ("ruinedwall_01", 1.35, 0.2, 2.579, false),
    ("ruinedwall_02", 1.888, 0.599, 3.525, false),
    ("ruinedwall_03", 1.95, 1.8, 4.674, false),
    ("ruinedwall_04", 3.4, 0.2, 1.0, false),
    ("ruinedwall_05", 3.53, 0.32, 0.76, true),
    ("russian_fence_01", 1.64, 0.08, 0.83, true),
    ("sandbag_dirtwall_01", 3.3, 0.8, 0.8, true),
    ("sandbag_dirtwall_lcorner_01", 1.0, 2.1, 0.65, true),
    ("sandbag_dirtwall_rcorner_01", 1.0, 2.1, 0.65, true),
    ("sandbag_wall_01", 1.0, 0.4, 0.45, true),
    ("sandbag_wall_02", 1.102, 0.752, 0.481, true),
    ("scaffolding_l_01", 18.0, 24.0, 7.5, false),
    ("sematary_l_gate", 3.013, 0.849, 5.526, false),
    ("shingles_l_gate", 1.2, 1.005, 3.7, false),
    ("shingles_r_gate", 1.2, 0.903, 3.463, false),
    ("shipping_crane", 2.85, 2.85, 10.0, false),
    ("simple_l_gate_01", 0.687, 0.758, 3.913, false),
    ("simple_l_right_gate_01", 0.656, 0.788, 5.076, false),
    ("solid_wood_gate_l", 0.991, 0.122, 1.561, false),
    ("square_oil_tank_01", 1.82, 0.76, 2.052, false),
    ("steel_staircase_01", 0.75, 2.9, 1.945, false),
    ("stepped_concrete_support", 2.988, 1.131, 5.289, false),
    ("stone_low_rough", 2.149, 0.665, 0.962, true),
    ("stone_m_01", 1.556, 0.82, 3.0, false),
    ("stone_m_pillar", 0.515, 1.275, 9.27, false),
    ("stone_support_01", 3.0, 1.103, 3.5, false),
    ("stove_tower_01", 1.7, 1.7, 8.05, false),
    ("stove_tower_02", 1.75, 1.75, 7.2, false),
    ("support_01", 3.01, 0.98, 3.386, false),
    ("support_02", 3.054, 0.564, 3.61, false),
    ("support_02_post", 0.901, 1.139, 4.714, false),
    ("support_03", 1.0, 0.741, 1.944, false),
    ("support_03_lg_ramp_l", 3.007, 0.718, 1.944, false),
    ("support_03_lg_ramp_r", 3.007, 0.718, 1.944, false),
    ("support_03_sm_ramp_l", 1.503, 0.718, 1.944, false),
    ("support_03_sm_ramp_r", 1.503, 0.718, 1.944, false),
    ("support_03_vaultable", 1.0, 0.741, 1.944, true),
    ("support_bunker_01", 2.988, 1.131, 5.289, false),
    ("support_medieval_castle", 3.0, 2.763, 7.136, false),
    ("support_medieval_castle_corner", 3.286, 3.31, 7.345, false),
    ("support_stone_grass_01", 3.01, 0.98, 3.386, false),
    ("t34_big_wheel_stack", 1.123, 1.088, 0.875, false),
    ("t34_big_wheel_stack_low", 1.16, 1.186, 0.462, false),
    ("t34_small_wheel_stack", 0.627, 0.811, 0.749, false),
    ("tall_brick", 1.556, 0.82, 3.0, false),
    ("tall_left_01", 2.284, 0.942, 3.203, false),
    ("tall_plain_l_01", 2.916, 0.558, 3.8, false),
    ("tall_plaster", 1.556, 0.82, 3.0, false),
    ("tallgate_left_01", 0.982, 0.759, 4.668, false),
    ("tallgate_right_01", 1.18, 1.05, 3.6, false),
    ("tank_factory_turret_building", 14.956, 9.007, 5.966, false),
    ("telephone_line_junction", 0.18, 0.17, 4.7, false),
    ("telephone_pole_wired_01", 0.16, 0.185, 4.748, false),
    ("trench_concrete_l_01", 3.0, 0.716, 1.944, true),
    ("trench_concrete_m_01", 1.634, 0.64, 1.852, true),
    ("trench_concrete_post_01", 0.777, 0.766, 2.012, false),
    ("trenchwall_l_01", 1.0, 1.0, 2.0, true),
    ("trenchwall_l_01_nocover", 1.0, 1.0, 2.0, false),
    ("trenchwall_long_01", 2.0, 0.96, 1.598, true),
    ("trenchwall_m_01", 1.0, 0.982, 1.9, true),
    ("trenchwall_m_post_01", 0.717, 0.774, 0.847, false),
    ("turbine_large_01", 3.0, 1.6, 3.1, false),
    ("v2_gate", 3.511, 1.147, 2.867, false),
    ("v2_gate_capturable", 3.511, 1.147, 2.867, false),
    ("vineyards_01", 3.2, 0.2, 1.8, false),
    ("vineyards_02", 3.1, 0.2, 1.8, false),
    ("vineyards_03", 0.2, 0.2, 2.0, false),
    ("white_fence", 1.873, 0.1, 0.859, true),
    ("white_fence_post", 0.127, 0.137, 0.935, false),
    ("white_fence_post02", 0.084, 0.088, 2.371, false),
    ("wood_a_pole_wired", 0.23, 0.813, 4.711, false),
    ("wood_scaffolding", 1.935, 0.894, 3.506, false),
    ("wood_ship_track_small", 3.5, 0.6, 0.5, true),
    ("wood_support_canal", 3.488, 1.15, 3.848, false),
    ("wood_trench_wall_novault", 2.13, 0.981, 1.6, false),
    ("wood_wired_01", 0.16, 0.185, 4.748, false),
    ("wooden_log_trench_wall_01", 2.13, 0.981, 1.6, true),
    ("wooden_log_trench_wall_02", 1.238, 0.919, 1.647, true),
    (
        "wooden_log_trench_wall_corner_01",
        0.902,
        0.898,
        1.667,
        false,
    ),
    ("wooden_pier_no_walk", 6.32, 2.22, 3.373, false),
    ("wooden_pier_rural_small_wreck", 2.52, 0.9, 0.338, false),
    ("wooden_pier_wreck", 6.32, 2.22, 3.373, false),
    ("wooden_rubble_pile", 2.126, 1.039, 0.596, true),
    ("wooden_slat_trench_wall", 2.314, 0.163, 0.668, true),
    (
        "wooden_slat_trench_wall_corner_01",
        1.34,
        1.275,
        1.76,
        false,
    ),
    (
        "wooden_slat_trench_wall_corner_02",
        0.724,
        0.763,
        1.837,
        false,
    ),
    ("wooden_slat_trench_wall_short", 1.169, 0.883, 1.698, true),
    ("wooden_wall_support", 2.988, 1.39, 3.848, false),
    ("wooden_wirepole_01", 0.14, 0.122, 5.538, false),
    ("wrought_iron_gate", 1.1, 0.65, 4.0, false),
    ("wroughtiron_brick_m_01", 3.012, 0.401, 3.203, false),
    ("wroughtiron_s_01", 2.058, 0.452, 2.892, false),
    ("wroughtiron_s_post_01", 0.859, 1.3, 2.628, false),
];

/// The blueprint's file stem, lower case (`.../walls/wood/fence_01` gives `fence_01`).
pub fn prop_stem(ebp_name: &str) -> String {
    let n = ebp_name.to_ascii_lowercase();
    let stem = n.rsplit(['/', '\\']).next().unwrap_or(&n);
    stem.trim_end_matches(".rgd").to_string()
}

/// The retail wall piece `ebp_name` is, if it is one.
pub fn retail_wall_prop(ebp_name: &str) -> Option<RetailWallProp> {
    let stem = prop_stem(ebp_name);
    RETAIL_WALL_PROPS
        .binary_search_by(|row| row.0.cmp(stem.as_str()))
        .ok()
        .map(|i| {
            let (stem, half_len, half_depth, half_height, vaultable) = RETAIL_WALL_PROPS[i];
            RetailWallProp {
                stem,
                half_len,
                half_depth,
                half_height,
                vaultable,
            }
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_wall_table_is_sorted_and_unique() {
        for pair in RETAIL_WALL_PROPS.windows(2) {
            assert!(pair[0].0 < pair[1].0, "{} before {}", pair[0].0, pair[1].0);
        }
    }

    #[test]
    fn low_fences_vault_and_tall_walls_do_not() {
        let fence =
            retail_wall_prop("environment/art_ambient/objects/walls/wood/fence_long_01").unwrap();
        assert!(fence.vaultable);
        assert!((fence.half_len - 1.599).abs() < 1e-3 && (fence.half_depth - 0.118).abs() < 1e-3);
        assert!(!retail_wall_prop("fence_tall_01").unwrap().vaultable);
        assert!(retail_wall_prop("poznan_s_brick").unwrap().vaultable);
        assert!(
            !retail_wall_prop("poznan_s_brick_no_vault")
                .unwrap()
                .vaultable
        );
        // A gate post is a post: Langres' road gates stay open (BUG-178).
        let post = retail_wall_prop("ROUGH_M_GATE_POST_01.rgd").unwrap();
        assert!(post.half_len < 0.75 && !post.vaultable);
        assert!(retail_wall_prop("wild_hedge_01").is_none());
        assert!(retail_wall_prop("pine_l_02_fall").is_none());
    }
}
