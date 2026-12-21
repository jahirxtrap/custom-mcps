use serde_json::{Value, json};

use crate::compile::{
    Dict, Prim, ROOF, WALL, building, compile_spec, door_side, height, is_building, kind, nested, number, palette,
    rgb_to_hex,
};

const BUILDER_GD: &[&str] = &[
    "class_name FormBuilder",
    "",
    "static func build(root: Node3D, def: Dictionary) -> void:",
    "\tfor part: Dictionary in def.get(\"parts\", []):",
    "\t\tvar color := Color(str(part.get(\"color\", \"#888888\")))",
    "\t\tif part.has(\"box\"):",
    "\t\t\tvar at: Array = part.get(\"at\", [0, 0, 0])",
    "\t\t\tvar s: Array = part[\"box\"]",
    "\t\t\t_box(root, Vector3(s[0], s[1], s[2]), Vector3(at[0], at[1], at[2]), color)",
    "\t\telif part.has(\"tri\"):",
    "\t\t\t_tri(root, part[\"tri\"], color)",
    "",
    "static func _box(root: Node3D, size: Vector3, center: Vector3, color: Color) -> void:",
    "\tvar view := MeshInstance3D.new()",
    "\tview.position = center",
    "\tvar mesh := BoxMesh.new()",
    "\tmesh.size = size",
    "\tview.mesh = mesh",
    "\tvar mat := StandardMaterial3D.new()",
    "\tmat.albedo_color = color",
    "\tview.material_override = mat",
    "\troot.add_child(view)",
    "",
    "static func _tri(root: Node3D, verts: Array, color: Color) -> void:",
    "\tvar surface := SurfaceTool.new()",
    "\tsurface.begin(Mesh.PRIMITIVE_TRIANGLES)",
    "\tfor v: Array in verts:",
    "\t\tsurface.add_vertex(Vector3(v[0], v[1], v[2]))",
    "\tsurface.generate_normals()",
    "\tvar view := MeshInstance3D.new()",
    "\tview.mesh = surface.commit()",
    "\tvar mat := StandardMaterial3D.new()",
    "\tmat.albedo_color = color",
    "\tmat.cull_mode = BaseMaterial3D.CULL_DISABLED",
    "\tview.material_override = mat",
    "\troot.add_child(view)",
    "",
];
const HOUSE_NOTE: &str = "Feed to HouseBuilder.build(root, def) (matches Vorenth's house_builder.gd keys).";
const PRIMITIVES_NOTE: &str = "Save the gdscript as form_builder.gd; call FormBuilder.build(root, def) with the def.";

fn house(spec: &Dict) -> Result<Value, String> {
    let shape = building(spec)?;
    let colors = palette(spec)?;
    let roof = nested(Some(spec), "roof")?;
    Ok(json!({
        "format": "house_builder",
        "def": {
            "size": [shape.width, shape.depth],
            "height": height(spec, &shape)?,
            "roof_height": roof.map_or(Ok(1.6), |map| number(map, "height", 1.6))?,
            "wall_color": colors.raw(WALL),
            "roof_color": colors.raw(ROOF),
            "door": door_side(spec)?,
        },
        "note": HOUSE_NOTE,
    }))
}

fn part(prim: Prim) -> Value {
    match prim {
        Prim::Box { center, size, color } => json!({"box": size, "at": center, "color": rgb_to_hex(color)}),
        Prim::Tri { verts, color } => json!({"tri": verts, "color": rgb_to_hex(color)}),
    }
}

pub fn godot_def(spec: &Dict) -> Result<Value, String> {
    if is_building(&kind(spec)) {
        return house(spec);
    }
    let parts: Vec<Value> = compile_spec(spec)?.into_iter().map(part).collect();
    Ok(json!({
        "format": "primitives",
        "def": {"parts": parts},
        "gdscript": BUILDER_GD.join("\n"),
        "note": PRIMITIVES_NOTE,
    }))
}
