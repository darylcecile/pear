use super::*;

// The same operation names select the direct entries in pear_scalar.h.
macro_rules! ui_operations {
    ($($op:ident),* $(,)?) => {
        pub fn ui_primitive(name: &str) -> Option<(&'static str, &'static str)> {
            match name.strip_prefix("ui.")? {
                $(stringify!($op) => Some((concat!("std.ui.", stringify!($op)),
                    concat!("PEAR_UI_OP_", stringify!($op)))),)*
                _ => None,
            }
        }
    };
}
ui_operations!(
    open,
    close,
    next,
    pass,
    enter,
    leave,
    slot,
    end_slot,
    end_row,
    place,
    action,
    fired,
    fire,
    ran,
    restore,
    keep,
    key,
    rows,
    reuse,
    column,
    row,
    stack,
    scroll,
    lazy_column,
    spacer,
    divider,
    text,
    heading,
    status,
    progress,
    button,
    input,
    checkbox,
    switch_control,
    slider,
    canvas,
    end_canvas,
    rect,
    circle,
    line,
    paint_text,
    rgb,
    signal,
    tree,
    audit,
    find,
    click,
    type_text,
    press_key,
    screenshot,
    root_required,
    read_signal,
    gpu_draw,
    paint_vector,
    paint_image,
);

pub(super) fn register(
    mut add: impl FnMut(&str, Vec<(&'static str, Type, Ownership)>, Type, Option<&'static str>),
) {
    use Ownership::{Mut, Ref, Take};
    use Type::{Bool, Bytes, Float, Nat, String, Unit};
    let generic = Type::Variable("T".into());
    let ui = Type::named("std.ui.Ui");
    let style = Type::named("std.ui.Style");
    let err = Some("std.ui.UiError");
    let list = |name| Type::Named("List".into(), vec![Type::named(name)]);
    macro_rules! args {
        ($($name:ident: $ty:ident $($mode:ident)?),* $(,)?) => {
            vec![$((stringify!($name), $ty.clone(), args!(@mode $($mode)?))),*]
        };
        (@mode) => { Ref };
        (@mode $mode:ident) => { $mode };
    }
    let mut op = |name, args, ret, err| add(&format!("std.ui.{name}"), args, ret, err);
    op(
        "open",
        args!(title:String,width:Nat,height:Nat,headless:Bool),
        ui.clone(),
        err,
    );
    op("close", args!(ui:ui Mut), Unit, None);
    op("next", args!(ui:ui Mut), Bool, err);
    op("pass", args!(ui:ui Mut), Bool, None);
    op("enter", args!(ui:ui Mut,site:Nat,key:Nat), Unit, None);
    for name in ["leave", "end_slot"] {
        op(name, args!(ui:ui Mut), Unit, None);
    }
    op("end_row", args!(ui:ui Mut), Bool, None);
    for name in ["slot", "action"] {
        op(name, args!(ui:ui Mut,site:Nat), Nat, None);
    }
    for name in ["place", "fire", "end_canvas", "click"] {
        op(name, args!(ui:ui Mut,id:Nat), Unit, None);
    }
    op("fired", args!(ui:ui,id:Nat), Bool, None);
    op("ran", args!(ui:ui), Bool, None);
    op(
        "restore",
        args!(ui:ui Mut,site:Nat,value:generic Mut),
        Unit,
        None,
    );
    op(
        "keep",
        args!(ui:ui Mut,site:Nat,value:generic Take),
        Unit,
        None,
    );
    op("key", args!(ui:ui,site:Nat,value:generic), Nat, None);
    op(
        "rows",
        args!(ui:ui Mut,site:Nat,count:Nat,row_height:Float),
        Type::Tuple(vec![Nat, Nat]),
        None,
    );
    op(
        "reuse",
        args!(ui:ui Mut,site:Nat,inputs:generic),
        Bool,
        None,
    );
    for name in ["column", "row"] {
        op(
            name,
            args!(ui:ui Mut,site:Nat,gap:Float,style:style,content:Nat),
            Unit,
            None,
        );
    }
    op(
        "stack",
        args!(ui:ui Mut,site:Nat,style:style,content:Nat),
        Unit,
        None,
    );
    op(
        "scroll",
        args!(ui:ui Mut,site:Nat,label:String,style:style,content:Nat),
        Unit,
        None,
    );
    op(
        "lazy_column",
        args!(ui:ui Mut,site:Nat,row_height:Float,label:String,style:style,content:Nat),
        Unit,
        None,
    );
    for name in ["spacer", "divider"] {
        op(name, args!(ui:ui Mut,site:Nat,style:style), Unit, None);
    }
    for name in ["text", "status"] {
        op(
            name,
            args!(ui:ui Mut,site:Nat,value:String,style:style),
            Unit,
            None,
        );
    }
    op(
        "heading",
        args!(ui:ui Mut,site:Nat,value:String,level:Nat,style:style),
        Unit,
        None,
    );
    op(
        "progress",
        args!(ui:ui Mut,site:Nat,value:Float,label:String,style:style),
        Unit,
        None,
    );
    op(
        "button",
        args!(ui:ui Mut,site:Nat,label:String,action:Nat,style:style,disabled:Bool,name:String),
        Unit,
        None,
    );
    op(
        "input",
        args!(ui:ui Mut,site:Nat,value:String Mut,label:String,hint:String,style:style,password:Bool,multiline:Bool,action:Nat),
        Unit,
        None,
    );
    for name in ["checkbox", "switch_control"] {
        op(
            name,
            args!(ui:ui Mut,site:Nat,value:Bool Mut,label:String,style:style),
            Unit,
            None,
        );
    }
    op(
        "slider",
        args!(ui:ui Mut,site:Nat,value:Float Mut,label:String,minimum:Float,maximum:Float,step:Float,style:style),
        Unit,
        None,
    );
    op(
        "canvas",
        args!(ui:ui Mut,site:Nat,width:Float,height:Float,label:String,decorative:Bool,style:style),
        Nat,
        None,
    );
    op(
        "rect",
        args!(id:Nat,x:Float,y:Float,width:Float,height:Float,color:Nat,radius:Float,stroke:Float),
        Unit,
        None,
    );
    op(
        "circle",
        args!(id:Nat,x:Float,y:Float,radius:Float,color:Nat,stroke:Float),
        Unit,
        None,
    );
    op(
        "line",
        args!(id:Nat,x:Float,y:Float,x2:Float,y2:Float,color:Nat,width:Float),
        Unit,
        None,
    );
    op(
        "paint_text",
        args!(id:Nat,x:Float,y:Float,value:String,color:Nat,size:Float),
        Unit,
        None,
    );
    op(
        "gpu_draw",
        args!(id:Nat,kind:Nat,x:Float,y:Float,w:Float,h:Float,source:String),
        Unit,
        None,
    );
    op(
        "paint_vector",
        args!(id:Nat,kind:Nat,x:Float,y:Float,w:Float,h:Float,u:Float,v:Float,color:Nat),
        Unit,
        None,
    );
    op(
        "paint_image",
        args!(id:Nat,x:Float,y:Float,width:Float,height:Float,columns:Nat,rows:Nat,rgba:Bytes),
        Unit,
        None,
    );
    op(
        "rgb",
        args!(red:Nat,green:Nat,blue:Nat,alpha:Nat),
        Nat,
        None,
    );
    op(
        "signal",
        args!(value:generic),
        Type::Named("std.ui.Signal".into(), vec![generic.clone()]),
        None,
    );
    op("read_signal", args!(value:generic), generic.clone(), None);
    op("tree", args!(window:ui), list("std.ui.Accessible"), None);
    op("audit", args!(window:ui), list("std.ui.Issue"), None);
    op("find", args!(window:ui,role:String,name:String), Nat, None);
    op(
        "type_text",
        args!(window:ui Mut,id:Nat,value:String),
        Unit,
        None,
    );
    op("press_key", args!(window:ui Mut,key:String), Unit, None);
    op("screenshot", args!(window:ui,path:String), Unit, err);
    op("root_required", vec![], Unit, None);
}
