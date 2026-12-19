//! Compare the actual D3D constant encoder to the WebGL material catalog and
//! editor, without pretending these CPU assertions prove pixel equivalence.
#[path = "../src/material_model.rs"]
mod model;

use serde_json::Value;
use std::{path::Path, process::Command};

#[test]
fn resolved_uniforms_match_web_catalog_including_custom_models() {
    let script = r#"
global.window=global;
require('./src/LiquidDesktop/glass-materials.js');
const catalog=PrismGlassMaterials, keys=Object.keys(catalog), cases=[];
const id='user-0123456789abcdef0123456789abcdef';
function add(key,overrides={},presets=[]){
  const r=catalog.resolve(key,overrides,presets);
  cases.push({key,overrides,presets,name:r.name,resolved:r.key,
    fields:Object.fromEntries(Object.keys(catalog.ranges).map(k=>[k,r[k]])),
    legacy:r.legacy,pearl:r.model==='serpantinum',glasswork:r.model==='glasswork'});
}
for(const k of keys){
 add(k);add(k,{[k]:{blur:8.75,refraction:5,tintMin:.45,tintMax:.15,shadow:'0.7'}});
 for(const m of [undefined,'serpantinum'])for(const params of [{},{grain:.039}])
  add(id,{},[{id,name:' Custom ',baseStyle:k,model:m,parameters:params}]);
}
add('I',{I:{blur:catalog.I.blur}});add('Z');add(id,{},[{id,baseStyle:'Z'}]);
console.log(JSON.stringify(cases));
"#;
    let output = Command::new("node")
        .args(["-e", script])
        .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."))
        .output()
        .expect("Node.js (required by the Windows handoff)");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let cases: Vec<Value> = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(cases.len(), 6 * model::GLASS_STYLES.len() + 3);
    for case in &cases {
        let row = model::OpticalMaterial::resolve(
            case["key"].as_str().unwrap(),
            &case["overrides"],
            &case["presets"],
        );
        assert_eq!(row.key, case["resolved"].as_str().unwrap());
        assert_eq!(row.name, case["name"].as_str().unwrap());
        for (field, value) in case["fields"].as_object().unwrap() {
            assert_eq!(
                row.parameter(field),
                Some(value.as_f64().unwrap() as f32),
                "{case}: {field}"
            );
        }
        for (k, i) in [("glasswork", 1), ("legacy", 2), ("pearl", 3)] {
            assert_eq!(
                row.values[6][i] > 0.5,
                case[k].as_bool().unwrap(),
                "{k} flag: {case}"
            );
        }
    }
}
