# Generated from ryu_doc::error::Code by crates/ryucad/tests/python.rs:
# never edit it by hand. After adding a code, run
#   UPDATE_PYTHON=1 cargo test -p ryucad --test python
"""Every stable error code ryucad's products answer, and each one's exit
class: 1 the agent can fix it, 2 usage, 3 not a usable project, 4 not the
agent's fault."""

from enum import Enum


class Code(str, Enum):
    """A stable error code: never renamed or reused."""

    INVALID_JSON = "invalid_json"
    INVALID_DOCUMENT = "invalid_document"
    INVALID_QUANTITY = "invalid_quantity"
    INVALID_ID = "invalid_id"
    INVALID_PLACEMENT = "invalid_placement"
    UNKNOWN_FEATURE_TYPE = "unknown_feature_type"
    INVALID_PARAM = "invalid_param"
    DUPLICATE_ID = "duplicate_id"
    NOT_FOUND = "not_found"
    CONFLICT = "conflict"
    REBUILD_FAILED = "rebuild_failed"
    PROJECT_EXISTS = "project_exists"
    PROJECT_NOT_FOUND = "project_not_found"
    FORMAT_TOO_NEW = "format_too_new"
    USAGE = "usage"
    IO = "io"
    DAEMON = "daemon"
    INTERNAL = "internal"
    NO_LIVE_SESSION = "no_live_session"
    AMBIGUOUS_PARTICIPANT = "ambiguous_participant"
    NOTHING_TO_UNDO = "nothing_to_undo"
    UNDO_CONFLICT = "undo_conflict"
    UNKNOWN_SETTING = "unknown_setting"
    INVALID_SETTING = "invalid_setting"
    NOT_A_GIT_REPO = "not_a_git_repo"
    MESH_FAILED = "mesh_failed"
    RENDER_TOO_LARGE = "render_too_large"
    PROJECT_DAMAGED = "project_damaged"
    REPAIR_CONFLICT = "repair_conflict"
    APP_NOT_INSTALLED = "app_not_installed"
    APP_FAILED = "app_failed"
    UNKNOWN_PARAMETER = "unknown_parameter"
    UNIT_MISMATCH = "unit_mismatch"
    PARAMETER_CYCLE = "parameter_cycle"
    HAS_DEPENDENTS = "has_dependents"
    SKETCH_UNSOLVED = "sketch_unsolved"
    SKETCH_OVERCONSTRAINED = "sketch_overconstrained"
    PROFILE_INVALID = "profile_invalid"
    INVALID_EXTENT = "invalid_extent"
    REFERENCE_FORWARD = "reference_forward"
    REFERENCE_WRONG_KIND = "reference_wrong_kind"
    DEPENDENCY_FAILED = "dependency_failed"
    REFERENCE_UNRESOLVED = "reference_unresolved"
    REFERENCE_SPLIT = "reference_split"
    REFERENCE_FOLLOWED = "reference_followed"
    PROJECTION_UNSUPPORTED = "projection_unsupported"
    REV_NOT_FOUND = "rev_not_found"
    CHECK_FAILED = "check_failed"
    MERGE_CONFLICT = "merge_conflict"
    NOT_MERGING = "not_merging"
    MERGE_UNSUPPORTED = "merge_unsupported"
    CONFLICT_NOT_FOUND = "conflict_not_found"
    PROPERTY_UNKNOWN = "property_unknown"
    PROPERTY_INVALID = "property_invalid"
    PART_NUMBER_INVALID = "part_number_invalid"
    PART_NUMBER_DUPLICATE = "part_number_duplicate"
    PART_ID_RETIRED = "part_id_retired"
    REVISION_SCHEME_LOCKED = "revision_scheme_locked"
    OPERATION_NO_EFFECT = "operation_no_effect"
    FEATURE_NO_EFFECT = "feature_no_effect"
    BEAD_END_LED_OUT = "bead_end_led_out"
    BODY_EMPTIED = "body_emptied"
    BOOLEAN_FAILED = "boolean_failed"
    BODY_CONSUMED = "body_consumed"
    RELEASE_NOT_READY = "release_not_ready"
    NOTHING_TO_RELEASE = "nothing_to_release"
    RELEASE_PENDING = "release_pending"
    RELEASE_FOLDER_UNSAFE = "release_folder_unsafe"
    RELEASE_TAG_CLASH = "release_tag_clash"
    REVIEW_UNAUTHENTICATED = "review_unauthenticated"
    REVIEW_NO_REMOTE = "review_no_remote"
    REVIEW_UNREACHABLE = "review_unreachable"
    REVIEW_NOT_INSTALLED = "review_not_installed"
    REVIEW_NOT_FOUND = "review_not_found"
    REVIEW_FORBIDDEN = "review_forbidden"
    REVIEW_PENDING = "review_pending"
    REVIEW_HEAD_MOVED = "review_head_moved"
    REVIEW_BASE_MOVED = "review_base_moved"
    REVIEW_FORK_NOT_INSTALLED = "review_fork_not_installed"
    REVIEW_LIMIT_EXCEEDED = "review_limit_exceeded"
    REVIEW_REFERENCE_INVALID = "review_reference_invalid"
    REVIEW_FAILED = "review_failed"
    TARGETS_MIXED = "targets_mixed"
    EDGE_LISTED_TWICE = "edge_listed_twice"
    BLEND_FAILED = "blend_failed"
    WRONG_PART_KIND = "wrong_part_kind"
    ASSEMBLY_CYCLE = "assembly_cycle"
    LABEL_NOT_FOUND = "label_not_found"
    LABEL_NOT_OFFICIAL = "label_not_official"
    INSTANCE_NOT_RELEASED = "instance_not_released"
    INSERT_CYCLE = "insert_cycle"
    INSERT_SOURCE_EMPTY = "insert_source_empty"
    INSERT_SOURCE_FAILED = "insert_source_failed"
    INSERT_OBSOLETE = "insert_obsolete"
    INSERT_BEHIND = "insert_behind"
    INSERT_NOT_RELEASED = "insert_not_released"
    BODY_DELETED = "body_deleted"
    INSTANCE_FIXED = "instance_fixed"
    CONNECTOR_UNSUPPORTED = "connector_unsupported"
    ASSEMBLY_UNSOLVED = "assembly_unsolved"
    ASSEMBLY_OVERCONSTRAINED = "assembly_overconstrained"
    MATE_OUT_OF_LIMITS = "mate_out_of_limits"
    IMPORT_FILE_MISSING = "import_file_missing"
    IMPORT_FILE_CHANGED = "import_file_changed"
    STEP_UNREADABLE = "step_unreadable"
    IMPORT_PRODUCT_MISSING = "import_product_missing"
    IMPORT_BODY_MISSING = "import_body_missing"
    IMPORT_EXTERNAL_MISSING = "import_external_missing"
    IMPORT_EXTERNAL_AMBIGUOUS = "import_external_ambiguous"
    IMPORT_FAILED = "import_failed"
    EXPORT_FAILED = "export_failed"
    EXPORT_UNREPRESENTABLE = "export_unrepresentable"
    REVIEW_NOT_IN_BETA = "review_not_in_beta"
    REVIEW_INVALID_REQUEST = "review_invalid_request"
    REVIEW_MERGE_UNAVAILABLE = "review_merge_unavailable"
    REVIEW_GITHUB_UNREACHABLE = "review_github_unreachable"
    BOM_ITEM_MISSING = "bom_item_missing"
    BOM_ITEM_DUPLICATE = "bom_item_duplicate"
    BOM_ITEM_UNUSED = "bom_item_unused"
    MEASURE_FAILED = "measure_failed"
    VIEW_NOT_FOUND = "view_not_found"
    APPEARANCE_UNRESOLVED = "appearance_unresolved"
    EXPLODE_NOT_FOUND = "explode_not_found"
    EXPLODE_UNRESOLVED = "explode_unresolved"
    MOTION_NOT_FOUND = "motion_not_found"
    MOTION_UNRESOLVED = "motion_unresolved"
    MOTION_PAST_LIMIT = "motion_past_limit"
    MOTION_BLOCKED = "motion_blocked"
    MOTION_INTERFERES = "motion_interferes"
    LIBRARY_MISSING = "library_missing"
    LIBRARY_NESTED = "library_nested"
    LIBRARY_UNIT_INVALID = "library_unit_invalid"
    LIBRARY_PIN_INVALID = "library_pin_invalid"
    LIBRARY_GRAPHIC_INVALID = "library_graphic_invalid"
    LIBRARY_OUT_OF_RANGE = "library_out_of_range"
    LIBRARY_PAD_INVALID = "library_pad_invalid"
    LIBRARY_LAYER_UNKNOWN = "library_layer_unknown"
    LIBRARY_COURTYARD_MISSING = "library_courtyard_missing"
    MODEL_FILE_MISSING = "model_file_missing"
    MODEL_FILE_CHANGED = "model_file_changed"
    MODEL_UNREADABLE = "model_unreadable"
    PIN_NOT_FOUND = "pin_not_found"
    PIN_WITHOUT_PAD = "pin_without_pad"
    PAD_WITHOUT_PIN = "pad_without_pin"
    PAD_MAPPED_TWICE = "pad_mapped_twice"
    BLOCK_CYCLE = "block_cycle"
    PORT_NOT_FOUND = "port_not_found"
    NET_NOT_FOUND = "net_not_found"
    NET_AMBIGUOUS = "net_ambiguous"
    BUS_MEMBER_DUPLICATE = "bus_member_duplicate"
    BUS_WIDTH_MISMATCH = "bus_width_mismatch"
    BUS_PORT_UNMAPPED = "bus_port_unmapped"
    BUS_MEMBER_UNUSED = "bus_member_unused"
    HARNESS_INVALID = "harness_invalid"
    HARNESS_TYPE_MISMATCH = "harness_type_mismatch"
    HARNESS_MEMBER_MISSING = "harness_member_missing"
    HARNESS_MEMBER_EXTRA = "harness_member_extra"
    HARNESS_PORT_UNMAPPED = "harness_port_unmapped"
    SCH_HARNESS_UNBUNDLED = "sch_harness_unbundled"
    NET_NAME_DUPLICATE = "net_name_duplicate"
    NET_HAS_PINS = "net_has_pins"
    PIN_CONFLICT = "pin_conflict"
    POWER_UNDRIVEN = "power_undriven"
    PIN_UNCONNECTED = "pin_unconnected"
    NC_CONNECTED = "nc_connected"
    NET_SINGLE_PIN = "net_single_pin"
    INPUT_UNDRIVEN = "input_undriven"
    REFDES_DUPLICATE = "refdes_duplicate"
    REFDES_MISSING = "refdes_missing"
    FOOTPRINT_MISSING = "footprint_missing"
    PAIR_UNMATCHED = "pair_unmatched"
    INTENT_CONFLICT = "intent_conflict"
    LIBRARY_FAULT = "library_fault"
    WAIVER_UNUSED = "waiver_unused"
    KICAD_UNREADABLE = "kicad_unreadable"
    KICAD_LEGACY_UNSUPPORTED = "kicad_legacy_unsupported"
    IMPORT_IGNORED = "import_ignored"
    IMPORT_ROUNDED = "import_rounded"
    IMPORT_POWER_SKIPPED = "import_power_skipped"
    IMPORT_DEMORGAN_DROPPED = "import_demorgan_dropped"
    IMPORT_LAYER_UNMAPPED = "import_layer_unmapped"
    IMPORT_MODEL_SKIPPED = "import_model_skipped"
    IMPORT_UNRESOLVED = "import_unresolved"
    IMPORT_FOOTPRINT_KEPT = "import_footprint_kept"
    IMPORT_VERSION_NEWER = "import_version_newer"
    IMPORT_EXISTS = "import_exists"
    IMPORT_NOT_FOUND = "import_not_found"
    IMPORT_ID_TAKEN = "import_id_taken"
    IMPORT_UNSUPPORTED = "import_unsupported"
    IMPORT_DROPPED = "import_dropped"
    IMPORT_RULE_DROPPED = "import_rule_dropped"
    IMPORT_VIA_IN_PAD = "import_via_in_pad"
    IMPORT_BLIND_VIAS = "import_blind_vias"
    IMPORT_SYMBOL_DIFFERS = "import_symbol_differs"
    IMPORT_SIM_MODEL_DROPPED = "import_sim_model_dropped"
    IMPORT_PART_MOVED = "import_part_moved"
    IMPORT_FOOTPRINT_MISSING = "import_footprint_missing"
    IMPORT_IMPLICIT_POWER = "import_implicit_power"
    IMPORT_RENAMED = "import_renamed"
    IMPORT_STACKUP_GUESSED = "import_stackup_guessed"
    IMPORT_NETLIST_DIFFERS = "import_netlist_differs"
    IMPORT_UNREADABLE = "import_unreadable"
    IMPORT_CODEPAGE_ASSUMED = "import_codepage_assumed"
    IMPORT_CONNECTION_AMBIGUOUS = "import_connection_ambiguous"
    IMPORT_SCOPE_AMBIGUOUS = "import_scope_ambiguous"
    IMPORT_SHAPE_AS_POUR = "import_shape_as_pour"
    IMPORT_FEATURE_DROPPED = "import_feature_dropped"
    IMPORT_VIA_NET_INFERRED = "import_via_net_inferred"
    IMPORT_JOIN_MISSING = "import_join_missing"
    WATCH_UNAVAILABLE = "watch_unavailable"
    MEMORY_BUDGET_TOO_SMALL = "memory_budget_too_small"
    EXPORT_MESH_FAULTS = "export_mesh_faults"
    EXPORT_TOO_LARGE = "export_too_large"
    NOT_A_BOARD = "not_a_board"
    ODB_UNREADABLE = "odb_unreadable"
    ODB_VERSION_UNSUPPORTED = "odb_version_unsupported"
    ODB_STEP_AMBIGUOUS = "odb_step_ambiguous"
    ODB_STEP_NOT_FOUND = "odb_step_not_found"
    ARCHIVE_UNSAFE = "archive_unsafe"
    BOARD_INPUT_MISSING = "board_input_missing"
    BOARD_INPUT_CHANGED = "board_input_changed"
    ODB_LAYER_UNREADABLE = "odb_layer_unreadable"
    ODB_SYMBOL_UNKNOWN = "odb_symbol_unknown"
    ODB_SYMBOL_CYCLE = "odb_symbol_cycle"
    ODB_COMPONENT_INVALID = "odb_component_invalid"
    ODB_EDA_INVALID = "odb_eda_invalid"
    ODB_FILE_INVALID = "odb_file_invalid"
    ODB_IGNORED = "odb_ignored"
    ODB_ROUNDED = "odb_rounded"
    ODB_ARC_INCONSISTENT = "odb_arc_inconsistent"
    ODB_FONT_MISSING_CHAR = "odb_font_missing_char"
    ODB_TEXT_DYNAMIC = "odb_text_dynamic"
    ODB_BARCODE_SKIPPED = "odb_barcode_skipped"
    ODB_INFO_MISSING = "odb_info_missing"
    NET_OPEN = "net_open"
    NET_SHORT = "net_short"
    NETLIST_POINT_OFF_COPPER = "netlist_point_off_copper"
    NET_CLAIM_MISMATCH = "net_claim_mismatch"
    NETLIST_FROM_PINS = "netlist_from_pins"
    NETLIST_MISSING = "netlist_missing"
    COPPER_INCOMPLETE = "copper_incomplete"
    COPPER_CONTACT_UNCERTAIN = "copper_contact_uncertain"
    CACHE_REMOTE_UNREACHABLE = "cache_remote_unreachable"
    CACHE_REMOTE_REFUSED = "cache_remote_refused"
    CACHE_ENTRY_BAD = "cache_entry_bad"
    WORKTREE_NOT_FOUND = "worktree_not_found"
    WORKTREE_DIRTY = "worktree_dirty"
    CHECKOUT_DIRTY = "checkout_dirty"
    BRANCH_IN_WORKTREE = "branch_in_worktree"
    MERGE_IN_PROGRESS = "merge_in_progress"
    GIT_FAILED = "git_failed"
    DEPENDENCY_INVALID = "dependency_invalid"
    DEPENDENCY_MISSING = "dependency_missing"
    DEPENDENCY_NOT_FETCHED = "dependency_not_fetched"
    DEPENDENCY_FETCH_FAILED = "dependency_fetch_failed"
    DEPENDENCY_URL_CREDENTIAL = "dependency_url_credential"
    DEPENDENCY_PROJECT_MISMATCH = "dependency_project_mismatch"
    DEPENDENCY_REWRITTEN = "dependency_rewritten"
    DEPENDENCY_UNLOCKED = "dependency_unlocked"
    INSTANCE_FOREIGN_WORKING = "instance_foreign_working"
    INSTANCE_OUTDATED = "instance_outdated"
    LOCK_INVALID = "lock_invalid"
    LOCK_UNUSED = "lock_unused"
    PROJECT_ID_DUPLICATE = "project_id_duplicate"
    LAYOUT_STALE = "layout_stale"
    LAYOUT_INVALID = "layout_invalid"
    LAYOUT_RULE = "layout_rule"
    SHEET_FULL = "sheet_full"
    INSTRUCTION_CONFLICT = "instruction_conflict"
    INSTRUCTION_UNRESOLVED = "instruction_unresolved"
    REFDES_FORMAT_INVALID = "refdes_format_invalid"
    SCH_CROSSINGS = "sch_crossings"
    SCH_BENDS = "sch_bends"
    SCH_LONG_WIRE = "sch_long_wire"
    SCH_LABEL_WHERE_WIRE = "sch_label_where_wire"
    SCH_LABEL_CROWDED = "sch_label_crowded"
    SCH_WIRE_WHERE_LABEL = "sch_wire_where_label"
    SCH_DENSITY = "sch_density"
    SCH_FLOW_REVERSED = "sch_flow_reversed"
    SCH_PIN_OFF_GRID = "sch_pin_off_grid"
    SCH_IDIOM_MISSED = "sch_idiom_missed"
    PROJECT_ID_MISSING = "project_id_missing"
    CANCELLED = "cancelled"
    APPROVAL_RULE_INVALID = "approval_rule_invalid"
    PARAMETER_SHADOWS = "parameter_shadows"
    PARAMETER_UNUSED = "parameter_unused"
    DATUM_DEGENERATE = "datum_degenerate"
    DATUM_NO_INTERSECTION = "datum_no_intersection"
    DATUM_AMBIGUOUS = "datum_ambiguous"
    IMPORT_BUDGET_EXCEEDED = "import_budget_exceeded"
    PATH_DISCONNECTED = "path_disconnected"
    PATH_NOT_TANGENT = "path_not_tangent"
    PATH_SEGMENT_TWICE = "path_segment_twice"
    PATH_BRANCHES = "path_branches"
    PATH_INVALID = "path_invalid"
    HELIX_INVALID = "helix_invalid"
    LAYOUT_CONFLICT = "layout_conflict"
    SCH_POWER_SIDEWAYS = "sch_power_sideways"
    SCH_GROUND_SIDEWAYS = "sch_ground_sideways"
    SCH_LABEL_VERTICAL = "sch_label_vertical"
    SCH_JOG = "sch_jog"
    SCH_BYPASS_APART = "sch_bypass_apart"
    SCH_PIN_NAME_OUTSIDE = "sch_pin_name_outside"
    SCH_PORT_BENT = "sch_port_bent"
    SCH_FLOATING = "sch_floating"
    SCH_RESISTOR_STYLE = "sch_resistor_style"
    SCH_OUT_OF_LINE = "sch_out_of_line"
    SCH_BANK_NOT_IN_ROW = "sch_bank_not_in_row"
    SCH_TOPOLOGY = "sch_topology"
    SCH_PART_FLIPPED = "sch_part_flipped"
    SCH_WIRE_WRAPS = "sch_wire_wraps"
    SWEEP_FAILED = "sweep_failed"
    LOFT_FAILED = "loft_failed"
    SHELL_FAILED = "shell_failed"
    OFFSET_FAILED = "offset_failed"
    MIRROR_FAILED = "mirror_failed"
    TWEAK_FAILED = "tweak_failed"
    EDIT_BUDGET_EXCEEDED = "edit_budget_exceeded"
    REGION_UNRESOLVED = "region_unresolved"
    SHEET_RESIZED = "sheet_resized"
    SCH_PAPER_FIT = "sch_paper_fit"
    SCH_FUNCTION_SPLIT = "sch_function_split"
    SCH_REGION_UNTITLED = "sch_region_untitled"
    WRONG_BODY_KIND = "wrong_body_kind"
    PARAMETER_INVALID = "parameter_invalid"
    PART_UNIDENTIFIED = "part_unidentified"
    PART_UNSOURCED = "part_unsourced"
    PARTS_SOURCE_UNREACHABLE = "parts_source_unreachable"
    PARTS_SOURCE_REFUSED = "parts_source_refused"
    PARTS_NOT_FOUND = "parts_not_found"
    PARTS_CACHE_STALE = "parts_cache_stale"
    PARTS_MISMATCH = "parts_mismatch"
    PART_OUT_OF_STOCK = "part_out_of_stock"
    PART_EXTENDED = "part_extended"
    PART_NO_DATA = "part_no_data"
    PARTS_RATE_LIMITED = "parts_rate_limited"
    PART_LIFECYCLE = "part_lifecycle"
    PARTS_FOOTPRINT_AMBIGUOUS = "parts_footprint_ambiguous"
    PARTS_PACKAGE_UNMAPPED = "parts_package_unmapped"
    SYMBOL_PINS_INVALID = "symbol_pins_invalid"
    KICAD_LIBRARY_MISSING = "kicad_library_missing"
    SHEET_METAL_FAILED = "sheet_metal_failed"
    FILL_FAILED = "fill_failed"
    EXTRACT_FAILED = "extract_failed"
    SEW_FAILED = "sew_failed"
    THICKEN_FAILED = "thicken_failed"
    ANNOTATION_NOT_FOUND = "annotation_not_found"
    ANNOTATION_STALE = "annotation_stale"
    ANNOTATION_CLAIMED = "annotation_claimed"
    MEASURE_NOT_FOUND = "measure_not_found"
    MEASURE_CHECK_FAILED = "measure_check_failed"
    PARTICIPANT_MODE = "participant_mode"
    REFERENCE_BODY = "reference_body"
    REFERENCE_NOT_SOLID = "reference_not_solid"
    REFERENCE_FACES_UNMESHED = "reference_faces_unmeshed"
    REFERENCE_FACES_DROPPED = "reference_faces_dropped"
    REFERENCE_FACES_SPLIT = "reference_faces_split"
    REFERENCE_UNORIENTED = "reference_unoriented"
    EXPORT_REFERENCE_MESH_ONLY = "export_reference_mesh_only"
    DRAFT_ANGLE_VARIES = "draft_angle_varies"
    THREAD_SIZE_MISMATCH = "thread_size_mismatch"
    HOLE_PLACE_OFF_FACE = "hole_place_off_face"
    HOLE_PLACE_AMBIGUOUS = "hole_place_ambiguous"
    EXPORT_SHEET_BREP_SKIPPED = "export_sheet_brep_skipped"
    DRAWING_NOT_FOUND = "drawing_not_found"
    BOARD_DOCUMENT_NOT_FOUND = "board_document_not_found"
    DRAWING_VIEW_FAILED = "drawing_view_failed"
    DRAWING_VIEW_UNCERTAIN = "drawing_view_uncertain"
    DRAWING_REFERENCE_UNRESOLVED = "drawing_reference_unresolved"
    DRAWING_REFERENCE_NOT_SHOWN = "drawing_reference_not_shown"
    TEMPLATE_NOT_FOUND = "template_not_found"
    DWG_VIEW_OVERLAP = "dwg_view_overlap"
    DWG_OUTSIDE = "dwg_outside"
    DWG_TEXT_OVERLAP = "dwg_text_overlap"
    DWG_DIMENSION_CROSSING = "dwg_dimension_crossing"
    DWG_OVERALL_UNDIMENSIONED = "dwg_overall_undimensioned"
    DWG_DRILL_TABLE_MISSING = "dwg_drill_table_missing"
    DWG_STACKUP_MISSING = "dwg_stackup_missing"
    DWG_BOTTOM_VIEW_MISSING = "dwg_bottom_view_missing"
    DWG_BOM_MISSING = "dwg_bom_missing"
    DWG_PART_NUMBER_MISSING = "dwg_part_number_missing"
    DWG_FIELD_MISSING = "dwg_field_missing"
    PCB_DECAP_FAR = "pcb_decap_far"
    PCB_IDIOM_APART = "pcb_idiom_apart"
    PCB_ROTATION_MIXED = "pcb_rotation_mixed"
    PCB_PIN1_INCONSISTENT = "pcb_pin1_inconsistent"
    PCB_OFF_GRID = "pcb_off_grid"
    PCB_OUT_OF_LINE = "pcb_out_of_line"
    PCB_CONNECTOR_INWARD = "pcb_connector_inward"
    PCB_CROWDED = "pcb_crowded"
    PCB_ACCESS_BLOCKED = "pcb_access_blocked"
    PCB_DETOUR = "pcb_detour"
    PCB_BENDS = "pcb_bends"
    PCB_JOG = "pcb_jog"
    PCB_RIGHT_ANGLE = "pcb_right_angle"
    PCB_OFFAXIS_ENTRY = "pcb_offaxis_entry"
    PCB_VIA_NEAR_PAD = "pcb_via_near_pad"
    PCB_UNDER_PART = "pcb_under_part"
    PCB_VIAS_PER_NET = "pcb_vias_per_net"
    PCB_SPLIT_CROSSING = "pcb_split_crossing"
    PCB_UNREFERENCED = "pcb_unreferenced"
    PCB_WIDTH_FOR_CURRENT = "pcb_width_for_current"
    PCB_PLANE_FRAGMENTED = "pcb_plane_fragmented"
    PCB_SWISS_CHEESE = "pcb_swiss_cheese"
    PCB_COPPER_IMBALANCE = "pcb_copper_imbalance"
    PCB_STITCHING_SPARSE = "pcb_stitching_sparse"
    PCB_DESIGNATOR_FAR = "pcb_designator_far"
    PCB_DESIGNATOR_STYLE = "pcb_designator_style"
    PCB_POLARITY_MARK_MISSING = "pcb_polarity_mark_missing"
    PCB_BOARD_TEXT_MISSING = "pcb_board_text_missing"
    PACKAGES_FORMAT_UNKNOWN = "packages_format_unknown"
    PACKAGE_FAILED = "package_failed"
    PACKAGE_INVALID = "package_invalid"
    RELEASE_OBSOLETE = "release_obsolete"
    SCH_OFF_SHEET_LOCAL = "sch_off_sheet_local"
    SCH_BUS_UNBUNDLED = "sch_bus_unbundled"
    STANDARDS_INVALID = "standards_invalid"
    SYM_PIN_OFF_GRID = "sym_pin_off_grid"
    SYM_PIN_SIDE = "sym_pin_side"
    SYM_PIN_INWARD = "sym_pin_inward"
    SYM_PIN_GROUP = "sym_pin_group"
    SYM_PIN_LENGTH = "sym_pin_length"
    SYM_SHAPE = "sym_shape"
    SYM_BODY_MARGIN = "sym_body_margin"
    SYM_UNITS = "sym_units"
    SYM_ACTIVE_LOW = "sym_active_low"
    STYLE_INVALID = "style_invalid"
    STYLE_LOCKED = "style_locked"
    LINT_RULE = "lint_rule"
    LINT_MANDATORY = "lint_mandatory"
    RULE_INVALID = "rule_invalid"
    RULE_OVERRIDDEN = "rule_overridden"
    TITLE_BLOCK_INVALID = "title_block_invalid"
    TITLE_BLOCK_IMAGE_UNSUPPORTED = "title_block_image_unsupported"
    SCH_CONTRAST = "sch_contrast"
    SCH_OVERRIDE_UNUSED = "sch_override_unused"
    SCH_INPUT_FLOATING = "sch_input_floating"
    SCH_DECOUPLING_MISSING = "sch_decoupling_missing"
    SCH_PULL_MISSING = "sch_pull_missing"
    SCH_LEVEL_MISMATCH = "sch_level_mismatch"
    SCH_INPUT_OVERVOLTAGE = "sch_input_overvoltage"
    SCH_CAP_RATING = "sch_cap_rating"
    SCH_RESISTOR_POWER = "sch_resistor_power"
    SCH_REGULATOR_INPUT = "sch_regulator_input"
    SCH_CONNECTOR_UNPROTECTED = "sch_connector_unprotected"
    SCH_TESTPOINT_MISSING = "sch_testpoint_missing"
    SCH_NAME_CONVENTION = "sch_name_convention"
    SCH_PART_SOURCING = "sch_part_sourcing"
    ANNOTATE_CONFLICT = "annotate_conflict"
    GITATTRIBUTES_MISSING = "gitattributes_missing"
    GIT_DRIVERS_MISSING = "git_drivers_missing"
    MERGE_FILES_LEFT = "merge_files_left"
    NON_CANONICAL = "non_canonical"
    UNKNOWN_FILE = "unknown_file"
    MODEL_ORPHANED = "model_orphaned"
    UNMERGED_PATH = "unmerged_path"
    GIT_HOOK_MISSING = "git_hook_missing"
    GIT_HOOK_FOREIGN = "git_hook_foreign"
    LAYOUT_PENDING = "layout_pending"
    SHEET_NOT_FOUND = "sheet_not_found"
    REF_UNRESOLVED = "ref_unresolved"
    REFDES_CLASH = "refdes_clash"
    NAME_CLASH = "name_clash"
    MERGE_FAULTS = "merge_faults"
    BOARD_CLASH = "board_clash"
    BOARD_UNCHECKED = "board_unchecked"
    LAYOUT_WHOLE = "layout_whole"
    BOARD_REDUNDANT = "board_redundant"
    COMPONENT_REDUNDANT = "component_redundant"
    SAME_PART = "same_part"
    BOARD_NOT_RELEASED = "board_not_released"
    BOARD_DRC_ERROR = "board_drc_error"
    COMPONENT_NOT_RELEASED = "component_not_released"
    COMPONENT_OBSOLETE = "component_obsolete"
    COMPONENT_OUTDATED = "component_outdated"
    LIBRARY_FOREIGN_WORKING = "library_foreign_working"
    BOM_UNIDENTIFIED = "bom_unidentified"
    BOARD_NOT_FOUND = "board_not_found"
    BOARD_EXISTS = "board_exists"
    BOARD_DESIGN_NOT_FOUND = "board_design_not_found"
    BOARD_OUTLINE_INVALID = "board_outline_invalid"
    BOARD_OUT_OF_RANGE = "board_out_of_range"
    BOARD_REF_AMBIGUOUS = "board_ref_ambiguous"
    BOARD_REFERENCE_NOT_FOUND = "board_reference_not_found"
    SWAP_NOT_PLACED = "swap_not_placed"
    SITE_NONE = "site_none"
    FANOUT_NONE = "fanout_none"
    BOARD_FOOTPRINT_UNSUPPORTED = "board_footprint_unsupported"
    BOARD_EDGE_CUT_OUTSIDE = "board_edge_cut_outside"
    MCAD_STALE = "mcad_stale"
    MODEL_PROJECT_MISSING = "model_project_missing"
    MESHER_NOT_INSTALLED = "mesher_not_installed"
    MESHER_FAILED = "mesher_failed"
    PCBA_UNREADABLE = "pcba_unreadable"
    PCBA_FORMAT_TOO_NEW = "pcba_format_too_new"
    PCBA_MODEL_MISSING = "pcba_model_missing"
    PCBA_MODEL_CHANGED = "pcba_model_changed"
    PCBA_MODEL_SCALED = "pcba_model_scaled"
    PCBA_PART_NOT_FOUND = "pcba_part_not_found"
    PCBA_MODEL_EMPTY = "pcba_model_empty"
    ENVELOPE_FACE_NOT_PLANAR = "envelope_face_not_planar"
    ENVELOPE_SKETCH_NOT_PARALLEL = "envelope_sketch_not_parallel"
    ENVELOPE_LOOP_OPEN = "envelope_loop_open"
    ENVELOPE_KEEPOUT_OPEN = "envelope_keepout_open"
    ENVELOPE_STALE = "envelope_stale"
    ENVELOPE_UNREADABLE = "envelope_unreadable"
    ENVELOPE_FORMAT_TOO_NEW = "envelope_format_too_new"
    MCAD_OWNED = "mcad_owned"
    ENVELOPE_UNAPPLIED = "envelope_unapplied"
    ENVELOPE_THICKNESS_UNKNOWN = "envelope_thickness_unknown"
    ENVELOPE_THICKNESS_DIFFERS = "envelope_thickness_differs"
    DRC_KEEPOUT_HEIGHT = "drc_keepout_height"
    KEEPOUT_HEIGHT_UNKNOWN = "keepout_height_unknown"
    BOARD_TEXT_MISSING_GLYPH = "board_text_missing_glyph"
    BOARD_NET_NOT_FOUND = "board_net_not_found"
    BOARD_UNPLACED = "board_unplaced"
    BOARD_PLACEMENT_ORPHAN = "board_placement_orphan"
    DRC_CLEARANCE = "drc_clearance"
    DRC_MASK_CLEARANCE = "drc_mask_clearance"
    DRC_SAME_NET_SPACING = "drc_same_net_spacing"
    DRC_VIA_IN_PAD = "drc_via_in_pad"
    DRC_MASK_SLIVER = "drc_mask_sliver"
    DRC_MASK_ON_PAD = "drc_mask_on_pad"
    DRC_PASTE_FORBIDDEN = "drc_paste_forbidden"
    DRC_PASTE_OFF_PAD = "drc_paste_off_pad"
    DRC_TRACK_WIDTH = "drc_track_width"
    DRC_DRILL = "drc_drill"
    DRC_ANNULAR_RING = "drc_annular_ring"
    DRC_HOLE_SPACING = "drc_hole_spacing"
    DRC_EDGE_CLEARANCE = "drc_edge_clearance"
    DRC_COURTYARD_OVERLAP = "drc_courtyard_overlap"
    DRC_COMPONENT_SPACING = "drc_component_spacing"
    PLACEMENT_ORIENTATION = "placement_orientation"
    PLACEMENT_SIDE = "placement_side"
    ROOM_OUTSIDE = "room_outside"
    ROOM_INTRUDER = "room_intruder"
    DRC_UNDER_PART = "drc_under_part"
    JUMPER_STATE_MISMATCH = "jumper_state_mismatch"
    DRC_COURTYARD_OPEN = "drc_courtyard_open"
    SILK_REF_OVERLAP = "silk_ref_overlap"
    BOARD_STACKUP_INVALID = "board_stackup_invalid"
    BOARD_LAYER_NOT_FOUND = "board_layer_not_found"
    DRC_VIA_SPAN = "drc_via_span"
    DRC_CONNECT_OFF_CENTRE = "drc_connect_off_centre"
    DRC_HOLE_CLEARANCE = "drc_hole_clearance"
    BOARD_CLASS_NOT_FOUND = "board_class_not_found"
    BOARD_ROOM_NOT_FOUND = "board_room_not_found"
    PART_CLASS_NOT_FOUND = "part_class_not_found"
    VIA_STYLE_NOT_FOUND = "via_style_not_found"
    LIBCOMP_JUMPER_NOT_JUMPER = "libcomp_jumper_not_jumper"
    BOARD_PRESET_NOT_FOUND = "board_preset_not_found"
    PRESET_LAYERS_MISMATCH = "preset_layers_mismatch"
    BOARD_STACKUP_UNOFFERED = "board_stackup_unoffered"
    BOARD_OUTLINE_MARK_STALE = "board_outline_mark_stale"
    STACKUP_ROLE = "stackup_role"
    STACKUP_PLANE_EMPTY = "stackup_plane_empty"
    RULE_SCOPE_UNRELIABLE = "rule_scope_unreliable"
    RULE_SCOPE_EMPTY = "rule_scope_empty"
    KEPT_CHECK_DIFFERED = "kept_check_differed"
    RULE_BELOW_PRESET = "rule_below_preset"
    WAIVER_EXCEEDED = "waiver_exceeded"
    FINDING_NOT_FOUND = "finding_not_found"
    FINDING_NOT_WAIVABLE = "finding_not_waivable"
    PRESET_IN_USE = "preset_in_use"
    PLACEMENT_CONSTRAINT_UNMET = "placement_constraint_unmet"
    PLACEMENT_NO_ROOM = "placement_no_room"
    DRC_KEEPOUT = "drc_keepout"
    BOARD_CONTOUR_INVALID = "board_contour_invalid"
    POUR_EMPTY = "pour_empty"
    POUR_THERMAL_STARVED = "pour_thermal_starved"
    POUR_NECK = "pour_neck"
    COPPER_ANTENNA = "copper_antenna"
    COPPER_ACUTE_ANGLE = "copper_acute_angle"
    COPPER_SLIVER = "copper_sliver"
    DRC_LAYER_PAIR = "drc_layer_pair"
    DRC_NECK = "drc_neck"
    ROUTE_LAYER = "route_layer"
    DRC_VIA_STYLE = "drc_via_style"
    ROUTE_VIA_COUNT = "route_via_count"
    ROUTE_VIA_MATCH = "route_via_match"
    ROUTE_CORNER = "route_corner"
    ROUTE_TOPOLOGY = "route_topology"
    ROUTE_STUB = "route_stub"
    ROUTE_EXPOSED = "route_exposed"
    ROUTE_PARALLEL = "route_parallel"
    VIA_STUB = "via_stub"
    DRC_DELAY = "drc_delay"
    DRC_PAIR_PHASE = "drc_pair_phase"
    DRC_CREEPAGE = "drc_creepage"
    DRC_LAYER_CLEARANCE = "drc_layer_clearance"
    TESTPOINT_STYLE = "testpoint_style"
    TESTPOINT_MISSING = "testpoint_missing"
    TESTPOINT_EXTRA = "testpoint_extra"
    SMD_TO_CORNER = "smd_to_corner"
    SMD_NECK = "smd_neck"
    SMD_ENTRY = "smd_entry"
    SMD_TO_PLANE = "smd_to_plane"
    ROUTE_BLOCKED = "route_blocked"
    ROUTE_AMBIGUOUS = "route_ambiguous"
    ROUTE_NO_ROOM = "route_no_room"
    ROUTE_NET_MISMATCH = "route_net_mismatch"
    ROUTE_CROSSES = "route_crosses"
    BOARD_LAYER_EMPTY = "board_layer_empty"
    SILK_OFF_BOARD = "silk_off_board"
    SILK_OVER_PAD = "silk_over_pad"
    SILK_OVER_VIA = "silk_over_via"
    SILK_OVERLAP = "silk_overlap"
    SILK_TEXT_SMALL = "silk_text_small"
    DESIGNATOR_UNREADABLE = "designator_unreadable"
    DESIGNATOR_UNDER_PART = "designator_under_part"
    PAIR_CROSSED = "pair_crossed"
    PAIR_NOT_FOUND = "pair_not_found"
    TUNE_NO_ROOM = "tune_no_room"
    TUNE_SHORT = "tune_short"
    DRC_PAIR_GAP = "drc_pair_gap"
    DRC_PAIR_UNCOUPLED = "drc_pair_uncoupled"
    DRC_PAIR_SKEW = "drc_pair_skew"
    DRC_LENGTH = "drc_length"
    DRC_IMPEDANCE = "drc_impedance"
    DRC_REFERENCE_VOID = "drc_reference_void"
    DRC_REFERENCE_SPLIT = "drc_reference_split"
    IMPEDANCE_UNREACHABLE = "impedance_unreachable"
    IMPEDANCE_NO_DATA = "impedance_no_data"
    IMPEDANCE_OUT_OF_RANGE = "impedance_out_of_range"
    FOOTPRINT_PADS_OVERLAP = "footprint_pads_overlap"
    FOOTPRINT_PAD_NUMBER_REPEATED = "footprint_pad_number_repeated"
    FOOTPRINT_COURTYARD_OPEN = "footprint_courtyard_open"
    FOOTPRINT_NO_REFERENCE = "footprint_no_reference"
    FOOTPRINT_PAD_UNMAPPED = "footprint_pad_unmapped"
    DRC_FAILED = "drc_failed"
    ITEM_NOT_FOUND = "item_not_found"
    ITEM_CLASS_UNKNOWN = "item_class_unknown"
    PART_NUMBER_UNSCHEMED = "part_number_unschemed"
    PART_NUMBER_DUPLICATE_ELSEWHERE = "part_number_duplicate_elsewhere"
    ITEM_LINK_DUPLICATE = "item_link_duplicate"
    ITEM_LINK_UNRESOLVED = "item_link_unresolved"
    ITEM_NUMBER_MISMATCH = "item_number_mismatch"
    ITEM_PCBA_MISMATCH = "item_pcba_mismatch"
    COMPONENT_UNSOURCED = "component_unsourced"
    COMPONENT_SERIES_UNSUPPORTED = "component_series_unsupported"
    FASTENER_PART_CHANGED = "fastener_part_changed"
    AML_COMPONENT_MISSING = "aml_component_missing"
    COMPONENTS_SOURCE_UNREACHABLE = "components_source_unreachable"
    COMPONENTS_SOURCE_REFUSED = "components_source_refused"
    COMPONENTS_CACHE_STALE = "components_cache_stale"
    HOLE_UNFASTENED = "hole_unfastened"
    FASTENER_UNHOLED = "fastener_unholed"
    FASTENER_SHORT = "fastener_short"
    FASTENER_LONG = "fastener_long"
    FASTENER_SIZE_MISMATCH = "fastener_size_mismatch"
    FASTENER_MISALIGNED = "fastener_misaligned"
    FASTENER_CANNOT_CHECK = "fastener_cannot_check"
    FASTENER_NO_LENGTH = "fastener_no_length"
    FASTENER_NEEDS_NUT = "fastener_needs_nut"
    BOM_UNLINKED = "bom_unlinked"
    BOM_LINE_TWICE = "bom_line_twice"
    BOM_UNREAD = "bom_unread"
    BOM_UNCOUNTED = "bom_uncounted"
    BOM_CYCLE = "bom_cycle"
    BOM_AMOUNT_MISSING = "bom_amount_missing"
    IMPORT_CONFLICT = "import_conflict"
    IMPORT_MISSING = "import_missing"
    IMPORT_AML_INCOMPLETE = "import_aml_incomplete"
    IMPORT_MAPPING_INVALID = "import_mapping_invalid"
    DOCUMENT_NOT_FOUND = "document_not_found"
    DOCUMENT_BYTES_MISSING = "document_bytes_missing"
    DOCUMENT_BYTES_CHANGED = "document_bytes_changed"
    DOCUMENT_FILE_UNKNOWN = "document_file_unknown"
    DOCUMENT_LARGE = "document_large"
    DOCUMENT_TOO_LARGE = "document_too_large"
    DOCUMENT_MISSING = "document_missing"
    DOCUMENT_UNRESOLVED = "document_unresolved"
    DOCUMENT_IN_USE = "document_in_use"
    DOCUMENT_RELEASED = "document_released"
    DOCUMENT_UNRELEASED = "document_unreleased"
    DOCUMENT_NOT_UPLOADED = "document_not_uploaded"
    DRIVE_NOT_CONNECTED = "drive_not_connected"
    DRIVE_FILE_UNAVAILABLE = "drive_file_unavailable"
    ITEM_HISTORY_LABEL_FOREIGN = "item_history_label_foreign"
    PART_NUMBER_TAKEN = "part_number_taken"
    LEDGER_UNAVAILABLE = "ledger_unavailable"
    ECO_NOT_FOUND = "eco_not_found"
    ECO_UNCOVERED = "eco_uncovered"
    ECO_AFFECTED_MISSING = "eco_affected_missing"
    ECO_AFFECTED_UNCHANGED = "eco_affected_unchanged"
    ECO_DISPOSITION_MISSING = "eco_disposition_missing"
    ECO_ROW_UNKNOWN = "eco_row_unknown"
    ECO_NUMBER_DUPLICATE = "eco_number_duplicate"
    ECO_IMPLEMENTED_CHANGED = "eco_implemented_changed"
    COMPLIANCE_REGULATION_UNKNOWN = "compliance_regulation_unknown"
    COMPLIANCE_REGULATION_IN_USE = "compliance_regulation_in_use"
    COMPLIANCE_CONFLICT = "compliance_conflict"
    COMPLIANCE_UNDECLARED = "compliance_undeclared"
    COMPLIANCE_EVIDENCE_EXPIRED = "compliance_evidence_expired"
    COMPLIANCE_EVIDENCE_EXPIRING = "compliance_evidence_expiring"
    COMPLIANCE_EVIDENCE_MISSING = "compliance_evidence_missing"
    COST_CURRENCY_MISSING = "cost_currency_missing"
    ECO_UNAPPROVED = "eco_unapproved"
    ECO_ATTESTATION_INVALID = "eco_attestation_invalid"
    ECO_ATTESTATION_MISSING = "eco_attestation_missing"
    ECO_ATTESTATION_REVOKED = "eco_attestation_revoked"
    ECO_ATTESTATION_UNKNOWN = "eco_attestation_unknown"
    REVIEW_ECO_NOT_AUTHOR = "review_eco_not_author"
    REVIEW_SELF_NOT_ALLOWED = "review_self_not_allowed"
    UNDO_RELEASED = "undo_released"
    REQUEST_TEMPLATE_DIFFERS = "request_template_differs"
    COPPER_DANGLING = "copper_dangling"
    SIM_MODEL_NOT_FOUND = "sim_model_not_found"
    SIM_MODEL_AMBIGUOUS = "sim_model_ambiguous"
    SIM_MODEL_PATH = "sim_model_path"
    SIM_MODEL_ENCRYPTED = "sim_model_encrypted"
    SIM_MODEL_UNSUPPORTED = "sim_model_unsupported"
    SIM_PIN_MAP = "sim_pin_map"
    SIM_VALUE_INVALID = "sim_value_invalid"
    SIM_PARSE = "sim_parse"
    SIM_UNDEFINED = "sim_undefined"
    SIM_NO_CONVERGENCE = "sim_no_convergence"
    SIM_TIMESTEP_TOO_SMALL = "sim_timestep_too_small"
    SIM_SINGULAR = "sim_singular"
    SIM_CAP_EXCEEDED = "sim_cap_exceeded"
    SIM_MEASURE = "sim_measure"
    SIM_FAILED = "sim_failed"
    SIM_MODEL_MISSING = "sim_model_missing"
    SIM_NET_NOT_FOUND = "sim_net_not_found"
    SIM_NET_TIED = "sim_net_tied"
    SIM_UNSETTLED = "sim_unsettled"
    SI_TOUCHSTONE_PARSE = "si_touchstone_parse"
    SI_TOUCHSTONE_UNSUPPORTED = "si_touchstone_unsupported"
    SI_NETWORK_INVALID = "si_network_invalid"
    SI_SINGULAR = "si_singular"
    SI_CAP_EXCEEDED = "si_cap_exceeded"
    SI_PORT_MAP = "si_port_map"
    SI_IMPEDANCE = "si_impedance"
    SI_RETURN_LOSS = "si_return_loss"
    SI_INSERTION_LOSS = "si_insertion_loss"
    SI_STUB = "si_stub"
    SI_SKEW = "si_skew"
    SI_OVERSHOOT = "si_overshoot"
    SI_UNDERSHOOT = "si_undershoot"
    SI_SIGNAL_TOP = "si_signal_top"
    SI_SIGNAL_BASE = "si_signal_base"
    SI_FLIGHT_TIME = "si_flight_time"
    SI_SLOPE = "si_slope"
    SI_OPEN = "si_open"
    SI_OUT_OF_RANGE = "si_out_of_range"
    SI_NOT_PASSIVE = "si_not_passive"
    SI_NOT_CAUSAL = "si_not_causal"
    PI_IR_DROP = "pi_ir_drop"
    PI_CURRENT_DENSITY = "pi_current_density"
    PI_DECOUPLING_FAR = "pi_decoupling_far"
    PI_NO_DATA = "pi_no_data"
    PI_UNCONVERGED = "pi_unconverged"
    REVIEW_BUS_PULLUP = "review_bus_pullup"
    REVIEW_RESET_FLOATING = "review_reset_floating"
    REVIEW_REGULATOR_CAPS = "review_regulator_caps"
    REVIEW_CRYSTAL_LOAD = "review_crystal_load"
    REVIEW_USB_C_CC = "review_usb_c_cc"
    REVIEW_CONNECTOR_ESD = "review_connector_esd"
    REVIEW_UNUSED_INPUT = "review_unused_input"
    REVIEW_LED_CURRENT = "review_led_current"
    REVIEW_DIVIDER_RATIO = "review_divider_ratio"
    REVIEW_CHECKLIST = "review_checklist"
    REVIEW_NOTE = "review_note"
    REVIEW_STALE = "review_stale"
    REVIEW_NOT_READY = "review_not_ready"
    REVIEW_RECORD_NOT_FOUND = "review_record_not_found"
    COMMENT_NOT_FOUND = "comment_not_found"
    COMMENT_NOT_OPEN = "comment_not_open"
    COMMENT_STALE = "comment_stale"
    COMMENT_OUTDATED = "comment_outdated"
    ASSUMPTION_OPEN = "assumption_open"
    QUERY_INVALID = "query_invalid"
    FIELD_UNBOUNDED = "field_unbounded"
    FIELD_TOO_LARGE = "field_too_large"
    EXPORT_FIELD_UNSUPPORTED = "export_field_unsupported"
    ENSURE_EMPTIES_PART = "ensure_empties_part"
    NOTE_TOO_LONG = "note_too_long"
    TITLE_BLOCK_PROPERTY_UNSET = "title_block_property_unset"
    RELEASE_BRANCH_MISSING = "release_branch_missing"
    REFERENCE_QUERY_EMPTY = "reference_query_empty"
    REFERENCE_QUERY_AMBIGUOUS = "reference_query_ambiguous"
    MANUFACTURE_NOT_SHEET = "manufacture_not_sheet"
    MANUFACTURE_NEEDS_DRAWING = "manufacture_needs_drawing"
    MANUFACTURE_UNRELEASED = "manufacture_unreleased"
    MANUFACTURE_NO_MATERIAL = "manufacture_no_material"
    MANUFACTURE_INSERTS_DIFFER = "manufacture_inserts_differ"
    MASS_UNCERTAIN = "mass_uncertain"
    FONT_MISSING = "font_missing"
    FONT_MISMATCH = "font_mismatch"
    FONT_UNSUPPORTED = "font_unsupported"
    GLYPH_MISSING = "glyph_missing"
    TEXT_ISLANDS = "text_islands"
    AMBIGUOUS_REF = "ambiguous_ref"
    REF_SPELLING = "ref_spelling"
    BUSY = "busy"


#: Each code's exit class.
EXIT: dict[Code, int] = {
    Code.INVALID_JSON: 1,
    Code.INVALID_DOCUMENT: 1,
    Code.INVALID_QUANTITY: 1,
    Code.INVALID_ID: 1,
    Code.INVALID_PLACEMENT: 1,
    Code.UNKNOWN_FEATURE_TYPE: 1,
    Code.INVALID_PARAM: 1,
    Code.DUPLICATE_ID: 1,
    Code.NOT_FOUND: 1,
    Code.CONFLICT: 1,
    Code.REBUILD_FAILED: 1,
    Code.PROJECT_EXISTS: 1,
    Code.PROJECT_NOT_FOUND: 3,
    Code.FORMAT_TOO_NEW: 3,
    Code.USAGE: 2,
    Code.IO: 4,
    Code.DAEMON: 4,
    Code.INTERNAL: 4,
    Code.NO_LIVE_SESSION: 1,
    Code.AMBIGUOUS_PARTICIPANT: 1,
    Code.NOTHING_TO_UNDO: 1,
    Code.UNDO_CONFLICT: 1,
    Code.UNKNOWN_SETTING: 1,
    Code.INVALID_SETTING: 1,
    Code.NOT_A_GIT_REPO: 1,
    Code.MESH_FAILED: 1,
    Code.RENDER_TOO_LARGE: 1,
    Code.PROJECT_DAMAGED: 3,
    Code.REPAIR_CONFLICT: 1,
    Code.APP_NOT_INSTALLED: 4,
    Code.APP_FAILED: 4,
    Code.UNKNOWN_PARAMETER: 1,
    Code.UNIT_MISMATCH: 1,
    Code.PARAMETER_CYCLE: 1,
    Code.HAS_DEPENDENTS: 1,
    Code.SKETCH_UNSOLVED: 1,
    Code.SKETCH_OVERCONSTRAINED: 1,
    Code.PROFILE_INVALID: 1,
    Code.INVALID_EXTENT: 1,
    Code.REFERENCE_FORWARD: 1,
    Code.REFERENCE_WRONG_KIND: 1,
    Code.DEPENDENCY_FAILED: 1,
    Code.REFERENCE_UNRESOLVED: 1,
    Code.REFERENCE_SPLIT: 1,
    Code.REFERENCE_FOLLOWED: 1,
    Code.PROJECTION_UNSUPPORTED: 1,
    Code.REV_NOT_FOUND: 1,
    Code.CHECK_FAILED: 1,
    Code.MERGE_CONFLICT: 1,
    Code.NOT_MERGING: 1,
    Code.MERGE_UNSUPPORTED: 1,
    Code.CONFLICT_NOT_FOUND: 1,
    Code.PROPERTY_UNKNOWN: 1,
    Code.PROPERTY_INVALID: 1,
    Code.PART_NUMBER_INVALID: 1,
    Code.PART_NUMBER_DUPLICATE: 1,
    Code.PART_ID_RETIRED: 1,
    Code.REVISION_SCHEME_LOCKED: 1,
    Code.OPERATION_NO_EFFECT: 1,
    Code.FEATURE_NO_EFFECT: 1,
    Code.BEAD_END_LED_OUT: 1,
    Code.BODY_EMPTIED: 1,
    Code.BOOLEAN_FAILED: 1,
    Code.BODY_CONSUMED: 1,
    Code.RELEASE_NOT_READY: 1,
    Code.NOTHING_TO_RELEASE: 1,
    Code.RELEASE_PENDING: 1,
    Code.RELEASE_FOLDER_UNSAFE: 1,
    Code.RELEASE_TAG_CLASH: 1,
    Code.REVIEW_UNAUTHENTICATED: 1,
    Code.REVIEW_NO_REMOTE: 1,
    Code.REVIEW_UNREACHABLE: 4,
    Code.REVIEW_NOT_INSTALLED: 1,
    Code.REVIEW_NOT_FOUND: 1,
    Code.REVIEW_FORBIDDEN: 1,
    Code.REVIEW_PENDING: 1,
    Code.REVIEW_HEAD_MOVED: 1,
    Code.REVIEW_BASE_MOVED: 1,
    Code.REVIEW_FORK_NOT_INSTALLED: 1,
    Code.REVIEW_LIMIT_EXCEEDED: 1,
    Code.REVIEW_REFERENCE_INVALID: 1,
    Code.REVIEW_FAILED: 4,
    Code.TARGETS_MIXED: 1,
    Code.EDGE_LISTED_TWICE: 1,
    Code.BLEND_FAILED: 1,
    Code.WRONG_PART_KIND: 1,
    Code.ASSEMBLY_CYCLE: 1,
    Code.LABEL_NOT_FOUND: 1,
    Code.LABEL_NOT_OFFICIAL: 1,
    Code.INSTANCE_NOT_RELEASED: 1,
    Code.INSERT_CYCLE: 1,
    Code.INSERT_SOURCE_EMPTY: 1,
    Code.INSERT_SOURCE_FAILED: 1,
    Code.INSERT_OBSOLETE: 1,
    Code.INSERT_BEHIND: 1,
    Code.INSERT_NOT_RELEASED: 1,
    Code.BODY_DELETED: 1,
    Code.INSTANCE_FIXED: 1,
    Code.CONNECTOR_UNSUPPORTED: 1,
    Code.ASSEMBLY_UNSOLVED: 1,
    Code.ASSEMBLY_OVERCONSTRAINED: 1,
    Code.MATE_OUT_OF_LIMITS: 1,
    Code.IMPORT_FILE_MISSING: 1,
    Code.IMPORT_FILE_CHANGED: 1,
    Code.STEP_UNREADABLE: 1,
    Code.IMPORT_PRODUCT_MISSING: 1,
    Code.IMPORT_BODY_MISSING: 1,
    Code.IMPORT_EXTERNAL_MISSING: 1,
    Code.IMPORT_EXTERNAL_AMBIGUOUS: 1,
    Code.IMPORT_FAILED: 1,
    Code.EXPORT_FAILED: 1,
    Code.EXPORT_UNREPRESENTABLE: 1,
    Code.REVIEW_NOT_IN_BETA: 1,
    Code.REVIEW_INVALID_REQUEST: 1,
    Code.REVIEW_MERGE_UNAVAILABLE: 1,
    Code.REVIEW_GITHUB_UNREACHABLE: 4,
    Code.BOM_ITEM_MISSING: 1,
    Code.BOM_ITEM_DUPLICATE: 1,
    Code.BOM_ITEM_UNUSED: 1,
    Code.MEASURE_FAILED: 1,
    Code.VIEW_NOT_FOUND: 1,
    Code.APPEARANCE_UNRESOLVED: 1,
    Code.EXPLODE_NOT_FOUND: 1,
    Code.EXPLODE_UNRESOLVED: 1,
    Code.MOTION_NOT_FOUND: 1,
    Code.MOTION_UNRESOLVED: 1,
    Code.MOTION_PAST_LIMIT: 1,
    Code.MOTION_BLOCKED: 1,
    Code.MOTION_INTERFERES: 1,
    Code.LIBRARY_MISSING: 1,
    Code.LIBRARY_NESTED: 1,
    Code.LIBRARY_UNIT_INVALID: 1,
    Code.LIBRARY_PIN_INVALID: 1,
    Code.LIBRARY_GRAPHIC_INVALID: 1,
    Code.LIBRARY_OUT_OF_RANGE: 1,
    Code.LIBRARY_PAD_INVALID: 1,
    Code.LIBRARY_LAYER_UNKNOWN: 1,
    Code.LIBRARY_COURTYARD_MISSING: 1,
    Code.MODEL_FILE_MISSING: 1,
    Code.MODEL_FILE_CHANGED: 1,
    Code.MODEL_UNREADABLE: 1,
    Code.PIN_NOT_FOUND: 1,
    Code.PIN_WITHOUT_PAD: 1,
    Code.PAD_WITHOUT_PIN: 1,
    Code.PAD_MAPPED_TWICE: 1,
    Code.BLOCK_CYCLE: 1,
    Code.PORT_NOT_FOUND: 1,
    Code.NET_NOT_FOUND: 1,
    Code.NET_AMBIGUOUS: 1,
    Code.BUS_MEMBER_DUPLICATE: 1,
    Code.BUS_WIDTH_MISMATCH: 1,
    Code.BUS_PORT_UNMAPPED: 1,
    Code.BUS_MEMBER_UNUSED: 1,
    Code.HARNESS_INVALID: 1,
    Code.HARNESS_TYPE_MISMATCH: 1,
    Code.HARNESS_MEMBER_MISSING: 1,
    Code.HARNESS_MEMBER_EXTRA: 1,
    Code.HARNESS_PORT_UNMAPPED: 1,
    Code.SCH_HARNESS_UNBUNDLED: 1,
    Code.NET_NAME_DUPLICATE: 1,
    Code.NET_HAS_PINS: 1,
    Code.PIN_CONFLICT: 1,
    Code.POWER_UNDRIVEN: 1,
    Code.PIN_UNCONNECTED: 1,
    Code.NC_CONNECTED: 1,
    Code.NET_SINGLE_PIN: 1,
    Code.INPUT_UNDRIVEN: 1,
    Code.REFDES_DUPLICATE: 1,
    Code.REFDES_MISSING: 1,
    Code.FOOTPRINT_MISSING: 1,
    Code.PAIR_UNMATCHED: 1,
    Code.INTENT_CONFLICT: 1,
    Code.LIBRARY_FAULT: 1,
    Code.WAIVER_UNUSED: 1,
    Code.KICAD_UNREADABLE: 1,
    Code.KICAD_LEGACY_UNSUPPORTED: 1,
    Code.IMPORT_IGNORED: 1,
    Code.IMPORT_ROUNDED: 1,
    Code.IMPORT_POWER_SKIPPED: 1,
    Code.IMPORT_DEMORGAN_DROPPED: 1,
    Code.IMPORT_LAYER_UNMAPPED: 1,
    Code.IMPORT_MODEL_SKIPPED: 1,
    Code.IMPORT_UNRESOLVED: 1,
    Code.IMPORT_FOOTPRINT_KEPT: 1,
    Code.IMPORT_VERSION_NEWER: 1,
    Code.IMPORT_EXISTS: 1,
    Code.IMPORT_NOT_FOUND: 1,
    Code.IMPORT_ID_TAKEN: 1,
    Code.IMPORT_UNSUPPORTED: 1,
    Code.IMPORT_DROPPED: 1,
    Code.IMPORT_RULE_DROPPED: 1,
    Code.IMPORT_VIA_IN_PAD: 1,
    Code.IMPORT_BLIND_VIAS: 1,
    Code.IMPORT_SYMBOL_DIFFERS: 1,
    Code.IMPORT_SIM_MODEL_DROPPED: 1,
    Code.IMPORT_PART_MOVED: 1,
    Code.IMPORT_FOOTPRINT_MISSING: 1,
    Code.IMPORT_IMPLICIT_POWER: 1,
    Code.IMPORT_RENAMED: 1,
    Code.IMPORT_STACKUP_GUESSED: 1,
    Code.IMPORT_NETLIST_DIFFERS: 1,
    Code.IMPORT_UNREADABLE: 1,
    Code.IMPORT_CODEPAGE_ASSUMED: 1,
    Code.IMPORT_CONNECTION_AMBIGUOUS: 1,
    Code.IMPORT_SCOPE_AMBIGUOUS: 1,
    Code.IMPORT_SHAPE_AS_POUR: 1,
    Code.IMPORT_FEATURE_DROPPED: 1,
    Code.IMPORT_VIA_NET_INFERRED: 1,
    Code.IMPORT_JOIN_MISSING: 1,
    Code.WATCH_UNAVAILABLE: 1,
    Code.MEMORY_BUDGET_TOO_SMALL: 1,
    Code.EXPORT_MESH_FAULTS: 1,
    Code.EXPORT_TOO_LARGE: 1,
    Code.NOT_A_BOARD: 1,
    Code.ODB_UNREADABLE: 1,
    Code.ODB_VERSION_UNSUPPORTED: 1,
    Code.ODB_STEP_AMBIGUOUS: 1,
    Code.ODB_STEP_NOT_FOUND: 1,
    Code.ARCHIVE_UNSAFE: 1,
    Code.BOARD_INPUT_MISSING: 1,
    Code.BOARD_INPUT_CHANGED: 1,
    Code.ODB_LAYER_UNREADABLE: 1,
    Code.ODB_SYMBOL_UNKNOWN: 1,
    Code.ODB_SYMBOL_CYCLE: 1,
    Code.ODB_COMPONENT_INVALID: 1,
    Code.ODB_EDA_INVALID: 1,
    Code.ODB_FILE_INVALID: 1,
    Code.ODB_IGNORED: 1,
    Code.ODB_ROUNDED: 1,
    Code.ODB_ARC_INCONSISTENT: 1,
    Code.ODB_FONT_MISSING_CHAR: 1,
    Code.ODB_TEXT_DYNAMIC: 1,
    Code.ODB_BARCODE_SKIPPED: 1,
    Code.ODB_INFO_MISSING: 1,
    Code.NET_OPEN: 1,
    Code.NET_SHORT: 1,
    Code.NETLIST_POINT_OFF_COPPER: 1,
    Code.NET_CLAIM_MISMATCH: 1,
    Code.NETLIST_FROM_PINS: 1,
    Code.NETLIST_MISSING: 1,
    Code.COPPER_INCOMPLETE: 1,
    Code.COPPER_CONTACT_UNCERTAIN: 1,
    Code.CACHE_REMOTE_UNREACHABLE: 4,
    Code.CACHE_REMOTE_REFUSED: 1,
    Code.CACHE_ENTRY_BAD: 1,
    Code.WORKTREE_NOT_FOUND: 1,
    Code.WORKTREE_DIRTY: 1,
    Code.CHECKOUT_DIRTY: 1,
    Code.BRANCH_IN_WORKTREE: 1,
    Code.MERGE_IN_PROGRESS: 1,
    Code.GIT_FAILED: 1,
    Code.DEPENDENCY_INVALID: 1,
    Code.DEPENDENCY_MISSING: 1,
    Code.DEPENDENCY_NOT_FETCHED: 1,
    Code.DEPENDENCY_FETCH_FAILED: 4,
    Code.DEPENDENCY_URL_CREDENTIAL: 1,
    Code.DEPENDENCY_PROJECT_MISMATCH: 1,
    Code.DEPENDENCY_REWRITTEN: 1,
    Code.DEPENDENCY_UNLOCKED: 1,
    Code.INSTANCE_FOREIGN_WORKING: 1,
    Code.INSTANCE_OUTDATED: 1,
    Code.LOCK_INVALID: 1,
    Code.LOCK_UNUSED: 1,
    Code.PROJECT_ID_DUPLICATE: 1,
    Code.LAYOUT_STALE: 1,
    Code.LAYOUT_INVALID: 1,
    Code.LAYOUT_RULE: 1,
    Code.SHEET_FULL: 1,
    Code.INSTRUCTION_CONFLICT: 1,
    Code.INSTRUCTION_UNRESOLVED: 1,
    Code.REFDES_FORMAT_INVALID: 1,
    Code.SCH_CROSSINGS: 1,
    Code.SCH_BENDS: 1,
    Code.SCH_LONG_WIRE: 1,
    Code.SCH_LABEL_WHERE_WIRE: 1,
    Code.SCH_LABEL_CROWDED: 1,
    Code.SCH_WIRE_WHERE_LABEL: 1,
    Code.SCH_DENSITY: 1,
    Code.SCH_FLOW_REVERSED: 1,
    Code.SCH_PIN_OFF_GRID: 1,
    Code.SCH_IDIOM_MISSED: 1,
    Code.PROJECT_ID_MISSING: 1,
    Code.CANCELLED: 4,
    Code.APPROVAL_RULE_INVALID: 1,
    Code.PARAMETER_SHADOWS: 1,
    Code.PARAMETER_UNUSED: 1,
    Code.DATUM_DEGENERATE: 1,
    Code.DATUM_NO_INTERSECTION: 1,
    Code.DATUM_AMBIGUOUS: 1,
    Code.IMPORT_BUDGET_EXCEEDED: 1,
    Code.PATH_DISCONNECTED: 1,
    Code.PATH_NOT_TANGENT: 1,
    Code.PATH_SEGMENT_TWICE: 1,
    Code.PATH_BRANCHES: 1,
    Code.PATH_INVALID: 1,
    Code.HELIX_INVALID: 1,
    Code.LAYOUT_CONFLICT: 1,
    Code.SCH_POWER_SIDEWAYS: 1,
    Code.SCH_GROUND_SIDEWAYS: 1,
    Code.SCH_LABEL_VERTICAL: 1,
    Code.SCH_JOG: 1,
    Code.SCH_BYPASS_APART: 1,
    Code.SCH_PIN_NAME_OUTSIDE: 1,
    Code.SCH_PORT_BENT: 1,
    Code.SCH_FLOATING: 1,
    Code.SCH_RESISTOR_STYLE: 1,
    Code.SCH_OUT_OF_LINE: 1,
    Code.SCH_BANK_NOT_IN_ROW: 1,
    Code.SCH_TOPOLOGY: 1,
    Code.SCH_PART_FLIPPED: 1,
    Code.SCH_WIRE_WRAPS: 1,
    Code.SWEEP_FAILED: 1,
    Code.LOFT_FAILED: 1,
    Code.SHELL_FAILED: 1,
    Code.OFFSET_FAILED: 1,
    Code.MIRROR_FAILED: 1,
    Code.TWEAK_FAILED: 1,
    Code.EDIT_BUDGET_EXCEEDED: 1,
    Code.REGION_UNRESOLVED: 1,
    Code.SHEET_RESIZED: 1,
    Code.SCH_PAPER_FIT: 1,
    Code.SCH_FUNCTION_SPLIT: 1,
    Code.SCH_REGION_UNTITLED: 1,
    Code.WRONG_BODY_KIND: 1,
    Code.PARAMETER_INVALID: 1,
    Code.PART_UNIDENTIFIED: 1,
    Code.PART_UNSOURCED: 1,
    Code.PARTS_SOURCE_UNREACHABLE: 4,
    Code.PARTS_SOURCE_REFUSED: 1,
    Code.PARTS_NOT_FOUND: 1,
    Code.PARTS_CACHE_STALE: 1,
    Code.PARTS_MISMATCH: 1,
    Code.PART_OUT_OF_STOCK: 1,
    Code.PART_EXTENDED: 1,
    Code.PART_NO_DATA: 1,
    Code.PARTS_RATE_LIMITED: 4,
    Code.PART_LIFECYCLE: 1,
    Code.PARTS_FOOTPRINT_AMBIGUOUS: 1,
    Code.PARTS_PACKAGE_UNMAPPED: 1,
    Code.SYMBOL_PINS_INVALID: 1,
    Code.KICAD_LIBRARY_MISSING: 1,
    Code.SHEET_METAL_FAILED: 1,
    Code.FILL_FAILED: 1,
    Code.EXTRACT_FAILED: 1,
    Code.SEW_FAILED: 1,
    Code.THICKEN_FAILED: 1,
    Code.ANNOTATION_NOT_FOUND: 1,
    Code.ANNOTATION_STALE: 1,
    Code.ANNOTATION_CLAIMED: 1,
    Code.MEASURE_NOT_FOUND: 1,
    Code.MEASURE_CHECK_FAILED: 1,
    Code.PARTICIPANT_MODE: 1,
    Code.REFERENCE_BODY: 1,
    Code.REFERENCE_NOT_SOLID: 1,
    Code.REFERENCE_FACES_UNMESHED: 1,
    Code.REFERENCE_FACES_DROPPED: 1,
    Code.REFERENCE_FACES_SPLIT: 1,
    Code.REFERENCE_UNORIENTED: 1,
    Code.EXPORT_REFERENCE_MESH_ONLY: 1,
    Code.DRAFT_ANGLE_VARIES: 1,
    Code.THREAD_SIZE_MISMATCH: 1,
    Code.HOLE_PLACE_OFF_FACE: 1,
    Code.HOLE_PLACE_AMBIGUOUS: 1,
    Code.EXPORT_SHEET_BREP_SKIPPED: 1,
    Code.DRAWING_NOT_FOUND: 1,
    Code.BOARD_DOCUMENT_NOT_FOUND: 1,
    Code.DRAWING_VIEW_FAILED: 1,
    Code.DRAWING_VIEW_UNCERTAIN: 1,
    Code.DRAWING_REFERENCE_UNRESOLVED: 1,
    Code.DRAWING_REFERENCE_NOT_SHOWN: 1,
    Code.TEMPLATE_NOT_FOUND: 1,
    Code.DWG_VIEW_OVERLAP: 1,
    Code.DWG_OUTSIDE: 1,
    Code.DWG_TEXT_OVERLAP: 1,
    Code.DWG_DIMENSION_CROSSING: 1,
    Code.DWG_OVERALL_UNDIMENSIONED: 1,
    Code.DWG_DRILL_TABLE_MISSING: 1,
    Code.DWG_STACKUP_MISSING: 1,
    Code.DWG_BOTTOM_VIEW_MISSING: 1,
    Code.DWG_BOM_MISSING: 1,
    Code.DWG_PART_NUMBER_MISSING: 1,
    Code.DWG_FIELD_MISSING: 1,
    Code.PCB_DECAP_FAR: 1,
    Code.PCB_IDIOM_APART: 1,
    Code.PCB_ROTATION_MIXED: 1,
    Code.PCB_PIN1_INCONSISTENT: 1,
    Code.PCB_OFF_GRID: 1,
    Code.PCB_OUT_OF_LINE: 1,
    Code.PCB_CONNECTOR_INWARD: 1,
    Code.PCB_CROWDED: 1,
    Code.PCB_ACCESS_BLOCKED: 1,
    Code.PCB_DETOUR: 1,
    Code.PCB_BENDS: 1,
    Code.PCB_JOG: 1,
    Code.PCB_RIGHT_ANGLE: 1,
    Code.PCB_OFFAXIS_ENTRY: 1,
    Code.PCB_VIA_NEAR_PAD: 1,
    Code.PCB_UNDER_PART: 1,
    Code.PCB_VIAS_PER_NET: 1,
    Code.PCB_SPLIT_CROSSING: 1,
    Code.PCB_UNREFERENCED: 1,
    Code.PCB_WIDTH_FOR_CURRENT: 1,
    Code.PCB_PLANE_FRAGMENTED: 1,
    Code.PCB_SWISS_CHEESE: 1,
    Code.PCB_COPPER_IMBALANCE: 1,
    Code.PCB_STITCHING_SPARSE: 1,
    Code.PCB_DESIGNATOR_FAR: 1,
    Code.PCB_DESIGNATOR_STYLE: 1,
    Code.PCB_POLARITY_MARK_MISSING: 1,
    Code.PCB_BOARD_TEXT_MISSING: 1,
    Code.PACKAGES_FORMAT_UNKNOWN: 1,
    Code.PACKAGE_FAILED: 1,
    Code.PACKAGE_INVALID: 1,
    Code.RELEASE_OBSOLETE: 1,
    Code.SCH_OFF_SHEET_LOCAL: 1,
    Code.SCH_BUS_UNBUNDLED: 1,
    Code.STANDARDS_INVALID: 1,
    Code.SYM_PIN_OFF_GRID: 1,
    Code.SYM_PIN_SIDE: 1,
    Code.SYM_PIN_INWARD: 1,
    Code.SYM_PIN_GROUP: 1,
    Code.SYM_PIN_LENGTH: 1,
    Code.SYM_SHAPE: 1,
    Code.SYM_BODY_MARGIN: 1,
    Code.SYM_UNITS: 1,
    Code.SYM_ACTIVE_LOW: 1,
    Code.STYLE_INVALID: 1,
    Code.STYLE_LOCKED: 1,
    Code.LINT_RULE: 1,
    Code.LINT_MANDATORY: 1,
    Code.RULE_INVALID: 1,
    Code.RULE_OVERRIDDEN: 1,
    Code.TITLE_BLOCK_INVALID: 1,
    Code.TITLE_BLOCK_IMAGE_UNSUPPORTED: 1,
    Code.SCH_CONTRAST: 1,
    Code.SCH_OVERRIDE_UNUSED: 1,
    Code.SCH_INPUT_FLOATING: 1,
    Code.SCH_DECOUPLING_MISSING: 1,
    Code.SCH_PULL_MISSING: 1,
    Code.SCH_LEVEL_MISMATCH: 1,
    Code.SCH_INPUT_OVERVOLTAGE: 1,
    Code.SCH_CAP_RATING: 1,
    Code.SCH_RESISTOR_POWER: 1,
    Code.SCH_REGULATOR_INPUT: 1,
    Code.SCH_CONNECTOR_UNPROTECTED: 1,
    Code.SCH_TESTPOINT_MISSING: 1,
    Code.SCH_NAME_CONVENTION: 1,
    Code.SCH_PART_SOURCING: 1,
    Code.ANNOTATE_CONFLICT: 1,
    Code.GITATTRIBUTES_MISSING: 1,
    Code.GIT_DRIVERS_MISSING: 1,
    Code.MERGE_FILES_LEFT: 1,
    Code.NON_CANONICAL: 1,
    Code.UNKNOWN_FILE: 1,
    Code.MODEL_ORPHANED: 1,
    Code.UNMERGED_PATH: 1,
    Code.GIT_HOOK_MISSING: 1,
    Code.GIT_HOOK_FOREIGN: 1,
    Code.LAYOUT_PENDING: 1,
    Code.SHEET_NOT_FOUND: 1,
    Code.REF_UNRESOLVED: 1,
    Code.REFDES_CLASH: 1,
    Code.NAME_CLASH: 1,
    Code.MERGE_FAULTS: 1,
    Code.BOARD_CLASH: 1,
    Code.BOARD_UNCHECKED: 1,
    Code.LAYOUT_WHOLE: 1,
    Code.BOARD_REDUNDANT: 1,
    Code.COMPONENT_REDUNDANT: 1,
    Code.SAME_PART: 1,
    Code.BOARD_NOT_RELEASED: 1,
    Code.BOARD_DRC_ERROR: 1,
    Code.COMPONENT_NOT_RELEASED: 1,
    Code.COMPONENT_OBSOLETE: 1,
    Code.COMPONENT_OUTDATED: 1,
    Code.LIBRARY_FOREIGN_WORKING: 1,
    Code.BOM_UNIDENTIFIED: 1,
    Code.BOARD_NOT_FOUND: 1,
    Code.BOARD_EXISTS: 1,
    Code.BOARD_DESIGN_NOT_FOUND: 1,
    Code.BOARD_OUTLINE_INVALID: 1,
    Code.BOARD_OUT_OF_RANGE: 1,
    Code.BOARD_REF_AMBIGUOUS: 1,
    Code.BOARD_REFERENCE_NOT_FOUND: 1,
    Code.SWAP_NOT_PLACED: 1,
    Code.SITE_NONE: 1,
    Code.FANOUT_NONE: 1,
    Code.BOARD_FOOTPRINT_UNSUPPORTED: 1,
    Code.BOARD_EDGE_CUT_OUTSIDE: 1,
    Code.MCAD_STALE: 1,
    Code.MODEL_PROJECT_MISSING: 1,
    Code.MESHER_NOT_INSTALLED: 4,
    Code.MESHER_FAILED: 1,
    Code.PCBA_UNREADABLE: 1,
    Code.PCBA_FORMAT_TOO_NEW: 1,
    Code.PCBA_MODEL_MISSING: 1,
    Code.PCBA_MODEL_CHANGED: 1,
    Code.PCBA_MODEL_SCALED: 1,
    Code.PCBA_PART_NOT_FOUND: 1,
    Code.PCBA_MODEL_EMPTY: 1,
    Code.ENVELOPE_FACE_NOT_PLANAR: 1,
    Code.ENVELOPE_SKETCH_NOT_PARALLEL: 1,
    Code.ENVELOPE_LOOP_OPEN: 1,
    Code.ENVELOPE_KEEPOUT_OPEN: 1,
    Code.ENVELOPE_STALE: 1,
    Code.ENVELOPE_UNREADABLE: 1,
    Code.ENVELOPE_FORMAT_TOO_NEW: 1,
    Code.MCAD_OWNED: 1,
    Code.ENVELOPE_UNAPPLIED: 1,
    Code.ENVELOPE_THICKNESS_UNKNOWN: 1,
    Code.ENVELOPE_THICKNESS_DIFFERS: 1,
    Code.DRC_KEEPOUT_HEIGHT: 1,
    Code.KEEPOUT_HEIGHT_UNKNOWN: 1,
    Code.BOARD_TEXT_MISSING_GLYPH: 1,
    Code.BOARD_NET_NOT_FOUND: 1,
    Code.BOARD_UNPLACED: 1,
    Code.BOARD_PLACEMENT_ORPHAN: 1,
    Code.DRC_CLEARANCE: 1,
    Code.DRC_MASK_CLEARANCE: 1,
    Code.DRC_SAME_NET_SPACING: 1,
    Code.DRC_VIA_IN_PAD: 1,
    Code.DRC_MASK_SLIVER: 1,
    Code.DRC_MASK_ON_PAD: 1,
    Code.DRC_PASTE_FORBIDDEN: 1,
    Code.DRC_PASTE_OFF_PAD: 1,
    Code.DRC_TRACK_WIDTH: 1,
    Code.DRC_DRILL: 1,
    Code.DRC_ANNULAR_RING: 1,
    Code.DRC_HOLE_SPACING: 1,
    Code.DRC_EDGE_CLEARANCE: 1,
    Code.DRC_COURTYARD_OVERLAP: 1,
    Code.DRC_COMPONENT_SPACING: 1,
    Code.PLACEMENT_ORIENTATION: 1,
    Code.PLACEMENT_SIDE: 1,
    Code.ROOM_OUTSIDE: 1,
    Code.ROOM_INTRUDER: 1,
    Code.DRC_UNDER_PART: 1,
    Code.JUMPER_STATE_MISMATCH: 1,
    Code.DRC_COURTYARD_OPEN: 1,
    Code.SILK_REF_OVERLAP: 1,
    Code.BOARD_STACKUP_INVALID: 1,
    Code.BOARD_LAYER_NOT_FOUND: 1,
    Code.DRC_VIA_SPAN: 1,
    Code.DRC_CONNECT_OFF_CENTRE: 1,
    Code.DRC_HOLE_CLEARANCE: 1,
    Code.BOARD_CLASS_NOT_FOUND: 1,
    Code.BOARD_ROOM_NOT_FOUND: 1,
    Code.PART_CLASS_NOT_FOUND: 1,
    Code.VIA_STYLE_NOT_FOUND: 1,
    Code.LIBCOMP_JUMPER_NOT_JUMPER: 1,
    Code.BOARD_PRESET_NOT_FOUND: 1,
    Code.PRESET_LAYERS_MISMATCH: 1,
    Code.BOARD_STACKUP_UNOFFERED: 1,
    Code.BOARD_OUTLINE_MARK_STALE: 1,
    Code.STACKUP_ROLE: 1,
    Code.STACKUP_PLANE_EMPTY: 1,
    Code.RULE_SCOPE_UNRELIABLE: 1,
    Code.RULE_SCOPE_EMPTY: 1,
    Code.KEPT_CHECK_DIFFERED: 1,
    Code.RULE_BELOW_PRESET: 1,
    Code.WAIVER_EXCEEDED: 1,
    Code.FINDING_NOT_FOUND: 1,
    Code.FINDING_NOT_WAIVABLE: 1,
    Code.PRESET_IN_USE: 1,
    Code.PLACEMENT_CONSTRAINT_UNMET: 1,
    Code.PLACEMENT_NO_ROOM: 1,
    Code.DRC_KEEPOUT: 1,
    Code.BOARD_CONTOUR_INVALID: 1,
    Code.POUR_EMPTY: 1,
    Code.POUR_THERMAL_STARVED: 1,
    Code.POUR_NECK: 1,
    Code.COPPER_ANTENNA: 1,
    Code.COPPER_ACUTE_ANGLE: 1,
    Code.COPPER_SLIVER: 1,
    Code.DRC_LAYER_PAIR: 1,
    Code.DRC_NECK: 1,
    Code.ROUTE_LAYER: 1,
    Code.DRC_VIA_STYLE: 1,
    Code.ROUTE_VIA_COUNT: 1,
    Code.ROUTE_VIA_MATCH: 1,
    Code.ROUTE_CORNER: 1,
    Code.ROUTE_TOPOLOGY: 1,
    Code.ROUTE_STUB: 1,
    Code.ROUTE_EXPOSED: 1,
    Code.ROUTE_PARALLEL: 1,
    Code.VIA_STUB: 1,
    Code.DRC_DELAY: 1,
    Code.DRC_PAIR_PHASE: 1,
    Code.DRC_CREEPAGE: 1,
    Code.DRC_LAYER_CLEARANCE: 1,
    Code.TESTPOINT_STYLE: 1,
    Code.TESTPOINT_MISSING: 1,
    Code.TESTPOINT_EXTRA: 1,
    Code.SMD_TO_CORNER: 1,
    Code.SMD_NECK: 1,
    Code.SMD_ENTRY: 1,
    Code.SMD_TO_PLANE: 1,
    Code.ROUTE_BLOCKED: 1,
    Code.ROUTE_AMBIGUOUS: 1,
    Code.ROUTE_NO_ROOM: 1,
    Code.ROUTE_NET_MISMATCH: 1,
    Code.ROUTE_CROSSES: 1,
    Code.BOARD_LAYER_EMPTY: 1,
    Code.SILK_OFF_BOARD: 1,
    Code.SILK_OVER_PAD: 1,
    Code.SILK_OVER_VIA: 1,
    Code.SILK_OVERLAP: 1,
    Code.SILK_TEXT_SMALL: 1,
    Code.DESIGNATOR_UNREADABLE: 1,
    Code.DESIGNATOR_UNDER_PART: 1,
    Code.PAIR_CROSSED: 1,
    Code.PAIR_NOT_FOUND: 1,
    Code.TUNE_NO_ROOM: 1,
    Code.TUNE_SHORT: 1,
    Code.DRC_PAIR_GAP: 1,
    Code.DRC_PAIR_UNCOUPLED: 1,
    Code.DRC_PAIR_SKEW: 1,
    Code.DRC_LENGTH: 1,
    Code.DRC_IMPEDANCE: 1,
    Code.DRC_REFERENCE_VOID: 1,
    Code.DRC_REFERENCE_SPLIT: 1,
    Code.IMPEDANCE_UNREACHABLE: 1,
    Code.IMPEDANCE_NO_DATA: 1,
    Code.IMPEDANCE_OUT_OF_RANGE: 1,
    Code.FOOTPRINT_PADS_OVERLAP: 1,
    Code.FOOTPRINT_PAD_NUMBER_REPEATED: 1,
    Code.FOOTPRINT_COURTYARD_OPEN: 1,
    Code.FOOTPRINT_NO_REFERENCE: 1,
    Code.FOOTPRINT_PAD_UNMAPPED: 1,
    Code.DRC_FAILED: 1,
    Code.ITEM_NOT_FOUND: 1,
    Code.ITEM_CLASS_UNKNOWN: 1,
    Code.PART_NUMBER_UNSCHEMED: 1,
    Code.PART_NUMBER_DUPLICATE_ELSEWHERE: 1,
    Code.ITEM_LINK_DUPLICATE: 1,
    Code.ITEM_LINK_UNRESOLVED: 1,
    Code.ITEM_NUMBER_MISMATCH: 1,
    Code.ITEM_PCBA_MISMATCH: 1,
    Code.COMPONENT_UNSOURCED: 1,
    Code.COMPONENT_SERIES_UNSUPPORTED: 1,
    Code.FASTENER_PART_CHANGED: 1,
    Code.AML_COMPONENT_MISSING: 1,
    Code.COMPONENTS_SOURCE_UNREACHABLE: 4,
    Code.COMPONENTS_SOURCE_REFUSED: 1,
    Code.COMPONENTS_CACHE_STALE: 1,
    Code.HOLE_UNFASTENED: 1,
    Code.FASTENER_UNHOLED: 1,
    Code.FASTENER_SHORT: 1,
    Code.FASTENER_LONG: 1,
    Code.FASTENER_SIZE_MISMATCH: 1,
    Code.FASTENER_MISALIGNED: 1,
    Code.FASTENER_CANNOT_CHECK: 1,
    Code.FASTENER_NO_LENGTH: 1,
    Code.FASTENER_NEEDS_NUT: 1,
    Code.BOM_UNLINKED: 1,
    Code.BOM_LINE_TWICE: 1,
    Code.BOM_UNREAD: 1,
    Code.BOM_UNCOUNTED: 1,
    Code.BOM_CYCLE: 1,
    Code.BOM_AMOUNT_MISSING: 1,
    Code.IMPORT_CONFLICT: 1,
    Code.IMPORT_MISSING: 1,
    Code.IMPORT_AML_INCOMPLETE: 1,
    Code.IMPORT_MAPPING_INVALID: 1,
    Code.DOCUMENT_NOT_FOUND: 1,
    Code.DOCUMENT_BYTES_MISSING: 1,
    Code.DOCUMENT_BYTES_CHANGED: 1,
    Code.DOCUMENT_FILE_UNKNOWN: 1,
    Code.DOCUMENT_LARGE: 1,
    Code.DOCUMENT_TOO_LARGE: 1,
    Code.DOCUMENT_MISSING: 1,
    Code.DOCUMENT_UNRESOLVED: 1,
    Code.DOCUMENT_IN_USE: 1,
    Code.DOCUMENT_RELEASED: 1,
    Code.DOCUMENT_UNRELEASED: 1,
    Code.DOCUMENT_NOT_UPLOADED: 1,
    Code.DRIVE_NOT_CONNECTED: 4,
    Code.DRIVE_FILE_UNAVAILABLE: 1,
    Code.ITEM_HISTORY_LABEL_FOREIGN: 1,
    Code.PART_NUMBER_TAKEN: 1,
    Code.LEDGER_UNAVAILABLE: 4,
    Code.ECO_NOT_FOUND: 1,
    Code.ECO_UNCOVERED: 1,
    Code.ECO_AFFECTED_MISSING: 1,
    Code.ECO_AFFECTED_UNCHANGED: 1,
    Code.ECO_DISPOSITION_MISSING: 1,
    Code.ECO_ROW_UNKNOWN: 1,
    Code.ECO_NUMBER_DUPLICATE: 1,
    Code.ECO_IMPLEMENTED_CHANGED: 1,
    Code.COMPLIANCE_REGULATION_UNKNOWN: 1,
    Code.COMPLIANCE_REGULATION_IN_USE: 1,
    Code.COMPLIANCE_CONFLICT: 1,
    Code.COMPLIANCE_UNDECLARED: 1,
    Code.COMPLIANCE_EVIDENCE_EXPIRED: 1,
    Code.COMPLIANCE_EVIDENCE_EXPIRING: 1,
    Code.COMPLIANCE_EVIDENCE_MISSING: 1,
    Code.COST_CURRENCY_MISSING: 1,
    Code.ECO_UNAPPROVED: 1,
    Code.ECO_ATTESTATION_INVALID: 1,
    Code.ECO_ATTESTATION_MISSING: 1,
    Code.ECO_ATTESTATION_REVOKED: 1,
    Code.ECO_ATTESTATION_UNKNOWN: 1,
    Code.REVIEW_ECO_NOT_AUTHOR: 1,
    Code.REVIEW_SELF_NOT_ALLOWED: 1,
    Code.UNDO_RELEASED: 1,
    Code.REQUEST_TEMPLATE_DIFFERS: 1,
    Code.COPPER_DANGLING: 1,
    Code.SIM_MODEL_NOT_FOUND: 1,
    Code.SIM_MODEL_AMBIGUOUS: 1,
    Code.SIM_MODEL_PATH: 1,
    Code.SIM_MODEL_ENCRYPTED: 1,
    Code.SIM_MODEL_UNSUPPORTED: 1,
    Code.SIM_PIN_MAP: 1,
    Code.SIM_VALUE_INVALID: 1,
    Code.SIM_PARSE: 1,
    Code.SIM_UNDEFINED: 1,
    Code.SIM_NO_CONVERGENCE: 1,
    Code.SIM_TIMESTEP_TOO_SMALL: 1,
    Code.SIM_SINGULAR: 1,
    Code.SIM_CAP_EXCEEDED: 1,
    Code.SIM_MEASURE: 1,
    Code.SIM_FAILED: 1,
    Code.SIM_MODEL_MISSING: 1,
    Code.SIM_NET_NOT_FOUND: 1,
    Code.SIM_NET_TIED: 1,
    Code.SIM_UNSETTLED: 1,
    Code.SI_TOUCHSTONE_PARSE: 1,
    Code.SI_TOUCHSTONE_UNSUPPORTED: 1,
    Code.SI_NETWORK_INVALID: 1,
    Code.SI_SINGULAR: 1,
    Code.SI_CAP_EXCEEDED: 1,
    Code.SI_PORT_MAP: 1,
    Code.SI_IMPEDANCE: 1,
    Code.SI_RETURN_LOSS: 1,
    Code.SI_INSERTION_LOSS: 1,
    Code.SI_STUB: 1,
    Code.SI_SKEW: 1,
    Code.SI_OVERSHOOT: 1,
    Code.SI_UNDERSHOOT: 1,
    Code.SI_SIGNAL_TOP: 1,
    Code.SI_SIGNAL_BASE: 1,
    Code.SI_FLIGHT_TIME: 1,
    Code.SI_SLOPE: 1,
    Code.SI_OPEN: 1,
    Code.SI_OUT_OF_RANGE: 1,
    Code.SI_NOT_PASSIVE: 1,
    Code.SI_NOT_CAUSAL: 1,
    Code.PI_IR_DROP: 1,
    Code.PI_CURRENT_DENSITY: 1,
    Code.PI_DECOUPLING_FAR: 1,
    Code.PI_NO_DATA: 1,
    Code.PI_UNCONVERGED: 1,
    Code.REVIEW_BUS_PULLUP: 1,
    Code.REVIEW_RESET_FLOATING: 1,
    Code.REVIEW_REGULATOR_CAPS: 1,
    Code.REVIEW_CRYSTAL_LOAD: 1,
    Code.REVIEW_USB_C_CC: 1,
    Code.REVIEW_CONNECTOR_ESD: 1,
    Code.REVIEW_UNUSED_INPUT: 1,
    Code.REVIEW_LED_CURRENT: 1,
    Code.REVIEW_DIVIDER_RATIO: 1,
    Code.REVIEW_CHECKLIST: 1,
    Code.REVIEW_NOTE: 1,
    Code.REVIEW_STALE: 1,
    Code.REVIEW_NOT_READY: 1,
    Code.REVIEW_RECORD_NOT_FOUND: 1,
    Code.COMMENT_NOT_FOUND: 1,
    Code.COMMENT_NOT_OPEN: 1,
    Code.COMMENT_STALE: 1,
    Code.COMMENT_OUTDATED: 1,
    Code.ASSUMPTION_OPEN: 1,
    Code.QUERY_INVALID: 1,
    Code.FIELD_UNBOUNDED: 1,
    Code.FIELD_TOO_LARGE: 1,
    Code.EXPORT_FIELD_UNSUPPORTED: 1,
    Code.ENSURE_EMPTIES_PART: 1,
    Code.NOTE_TOO_LONG: 1,
    Code.TITLE_BLOCK_PROPERTY_UNSET: 1,
    Code.RELEASE_BRANCH_MISSING: 1,
    Code.REFERENCE_QUERY_EMPTY: 1,
    Code.REFERENCE_QUERY_AMBIGUOUS: 1,
    Code.MANUFACTURE_NOT_SHEET: 1,
    Code.MANUFACTURE_NEEDS_DRAWING: 1,
    Code.MANUFACTURE_UNRELEASED: 1,
    Code.MANUFACTURE_NO_MATERIAL: 1,
    Code.MANUFACTURE_INSERTS_DIFFER: 1,
    Code.MASS_UNCERTAIN: 1,
    Code.FONT_MISSING: 1,
    Code.FONT_MISMATCH: 1,
    Code.FONT_UNSUPPORTED: 1,
    Code.GLYPH_MISSING: 1,
    Code.TEXT_ISLANDS: 1,
    Code.AMBIGUOUS_REF: 1,
    Code.REF_SPELLING: 1,
    Code.BUSY: 4,
}
