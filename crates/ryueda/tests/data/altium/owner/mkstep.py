"""The 3D models embedded in minimal-clean.PcbLib and varied.PcbLib: each a rectangular box,
written as an AP214 manifold solid B-rep in millimetres, in footprint coordinates.

    python mkstep.py <dir>          minimal-clean's four
    python mkstep.py <dir> extra    and varied's three

Written for these fixtures; Apache-2.0 under the repository's licence."""
import sys
def box(name, x0, y0, z0, x1, y1, z1):
    ents = []
    def add(s):
        ents.append(s); return len(ents)
    pts = {}
    V = {}
    corners = [(x,y,z) for z in (z0,z1) for y in (y0,y1) for x in (x0,x1)]
    for i,(x,y,z) in enumerate(corners):
        p = add(f"CARTESIAN_POINT('',({x:.6f},{y:.6f},{z:.6f}))")
        V[i] = add(f"VERTEX_POINT('',#{p})")
        pts[i] = (x,y,z)
    def d(v): return add(f"DIRECTION('',({v[0]:.1f},{v[1]:.1f},{v[2]:.1f}))")
    edges = {}
    def edge(a,b):
        key = (min(a,b),max(a,b))
        if key not in edges:
            pa, pb = pts[key[0]], pts[key[1]]
            dv = tuple((pb[k]-pa[k]) for k in range(3)); L = max(abs(c) for c in dv)
            dv = tuple(c/L for c in dv)
            p = add(f"CARTESIAN_POINT('',({pa[0]:.6f},{pa[1]:.6f},{pa[2]:.6f}))")
            vec = add(f"VECTOR('',#{d(dv)},1.)")
            ln = add(f"LINE('',#{p},#{vec})")
            edges[key] = add(f"EDGE_CURVE('',#{V[key[0]]},#{V[key[1]]},#{ln},.T.)")
        return edges[key], (a,b) == key
    # faces: corner index = x + 2y + 4z ; loops counter-clockwise seen from outside
    faces = [((0,2,3,1),(0,0,-1)),((4,5,7,6),(0,0,1)),((0,1,5,4),(0,-1,0)),
             ((2,6,7,3),(0,1,0)),((0,4,6,2),(-1,0,0)),((1,3,7,5),(1,0,0))]
    fids = []
    for loop, n in faces:
        oes = []
        for i in range(4):
            e, same = edge(loop[i], loop[(i+1)%4])
            oes.append(add(f"ORIENTED_EDGE('',*,*,#{e},{'.T.' if same else '.F.'})"))
        el = add("EDGE_LOOP('',(" + ",".join(f"#{o}" for o in oes) + "))")
        fb = add(f"FACE_OUTER_BOUND('',#{el},.T.)")
        p0 = pts[loop[0]]
        o = add(f"CARTESIAN_POINT('',({p0[0]:.6f},{p0[1]:.6f},{p0[2]:.6f}))")
        ref = (1,0,0) if n[0]==0 else (0,1,0)
        ax = add(f"AXIS2_PLACEMENT_3D('',#{o},#{d(n)},#{d(ref)})")
        pl = add(f"PLANE('',#{ax})")
        fids.append(add(f"ADVANCED_FACE('',(#{fb}),#{pl},.T.)"))
    shell = add("CLOSED_SHELL('',(" + ",".join(f"#{f}" for f in fids) + "))")
    solid = add(f"MANIFOLD_SOLID_BREP('{name}',#{shell})")
    o = add("CARTESIAN_POINT('',(0.,0.,0.))")
    ax = add(f"AXIS2_PLACEMENT_3D('',#{o},#{d((0,0,1))},#{d((1,0,0))})")
    lu = add("( LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.) )")
    au = add("( NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.) )")
    su = add("( NAMED_UNIT(*) SI_UNIT($,.STERADIAN.) SOLID_ANGLE_UNIT() )")
    unc = add(f"UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.E-07),#{lu},'distance_accuracy_value','confusion accuracy')")
    ctx = add(f"( GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#{unc})) GLOBAL_UNIT_ASSIGNED_CONTEXT((#{lu},#{au},#{su})) REPRESENTATION_CONTEXT('Context #1','3D Context with UNIT and UNCERTAINTY') )")
    rep = add(f"ADVANCED_BREP_SHAPE_REPRESENTATION('',(#{ax},#{solid}),#{ctx})")
    appctx = add("APPLICATION_CONTEXT('core data for automotive mechanical design processes')")
    add(f"APPLICATION_PROTOCOL_DEFINITION('international standard','automotive_design',2000,#{appctx})")
    pc = add(f"PRODUCT_CONTEXT('',#{appctx},'mechanical')")
    prod = add(f"PRODUCT('{name}','{name}','',(#{pc}))")
    pdfc = add(f"PRODUCT_DEFINITION_CONTEXT('part definition',#{appctx},'design')")
    pdf = add(f"PRODUCT_DEFINITION_FORMATION('','',#{prod})")
    pd = add(f"PRODUCT_DEFINITION('design','',#{pdf},#{pdfc})")
    pds = add(f"PRODUCT_DEFINITION_SHAPE('','',#{pd})")
    add(f"SHAPE_DEFINITION_REPRESENTATION(#{pds},#{rep})")
    add(f"PRODUCT_RELATED_PRODUCT_CATEGORY('part',$,(#{prod}))")
    out = ["ISO-10303-21;", "HEADER;",
           "FILE_DESCRIPTION(('ryucad test fixture model'),'2;1');",
           f"FILE_NAME('{name}.step','2026-12-06T00:00:00',('Seiraiyu'),('Seiraiyu'),'mkstep.py','mkstep.py','');",
           "FILE_SCHEMA(('AUTOMOTIVE_DESIGN { 1 0 10303 214 1 1 1 1 }'));", "ENDSEC;", "DATA;"]
    out += [f"#{i+1}={s};" for i,s in enumerate(ents)]
    out += ["ENDSEC;", "END-ISO-10303-21;"]
    return "\n".join(out) + "\n"

MODELS = {
  # name: box in footprint coordinates, mm (x0,y0,z0,x1,y1,z1)
  "R0402_HD": (-0.5,-0.25,0,0.5,0.25,0.35),
  "C1210_HD": (-1.6,-1.25,0,1.6,1.25,2.5),
  "DF3E-3P-2V": (-6.75,-0.58,0,6.75,7.02,5.0),
  "Fiducial": (-0.5,-0.5,0,0.5,0.5,0.035),
}
if __name__ == "__main__":
    outdir = sys.argv[1]
    extra = {}
    if len(sys.argv) > 2 and sys.argv[2] == "extra":
        extra = {"SOIC16": (-1.95,-4.95,0.1,1.95,4.95,1.75), "HDR2x5": (-2.54,-6.35,0,2.54,6.35,8.5),
                 "SOIC8": (-1.95,-2.45,0.1,1.95,2.45,1.75)}
    for n, b in {**MODELS, **extra}.items():
        open(f"{outdir}/{n}.step", "w", newline="\n").write(box(n, *b))
