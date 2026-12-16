#include "ryukei-bench/src/occt/shim.h"
#include "ryukei-bench/src/occt.rs.h"

#include <BOPAlgo_ArgumentAnalyzer.hxx>
#include <BOPAlgo_CheckResult.hxx>
#include <BRepAlgoAPI_BooleanOperation.hxx>
#include <BRepBndLib.hxx>
#include <Bnd_Box.hxx>
#include <TopExp_Explorer.hxx>
#include <TopTools_ListOfShape.hxx>
#include <cmath>
#include <BRepLib.hxx>
#include <GCPnts_AbscissaPoint.hxx>
#include <GeomAdaptor_Curve.hxx>
#include <HLRAlgo_Projector.hxx>
#include <TopoDS.hxx>
#include <TopoDS_Edge.hxx>
#include <HLRBRep_Algo.hxx>
#include <HLRBRep_HLRToShape.hxx>
#include <gp_Ax2.hxx>
#include <chrono>
#include <stdexcept>
#include <BRepAlgoAPI_Cut.hxx>
#include <BRepAlgoAPI_Section.hxx>
#include <BRepAlgoAPI_Splitter.hxx>
#include <BRepBuilderAPI_MakeEdge.hxx>
#include <BRepBuilderAPI_MakeFace.hxx>
#include <BRepBuilderAPI_MakeVertex.hxx>
#include <BRepBuilderAPI_MakeWire.hxx>
#include <BRepBuilderAPI_MakeSolid.hxx>
#include <BRepBuilderAPI_NurbsConvert.hxx>
#include <BRepBuilderAPI_Sewing.hxx>
#include <BRepBuilderAPI_Transform.hxx>
#include <BRepAdaptor_Curve.hxx>
#include <BRepAdaptor_Surface.hxx>
#include <BRepOffsetAPI_DraftAngle.hxx>
#include <BRepAlgoAPI_Defeaturing.hxx>
#include <GeomAPI_ProjectPointOnSurf.hxx>
#include <GeomLProp_SLProps.hxx>
#include <Geom_Surface.hxx>
#include <gp_Dir.hxx>
#include <gp_Pnt.hxx>
#include <BRepExtrema_DistShapeShape.hxx>
#include <BRepFill_Filling.hxx>
#include <BRepFilletAPI_MakeChamfer.hxx>
#include <BRepFilletAPI_MakeFillet.hxx>
#include <BRepGProp.hxx>
#include <BRepMesh_IncrementalMesh.hxx>
#include <BRepOffsetAPI_MakeOffsetShape.hxx>
#include <BRepOffset_MakeOffset.hxx>
#include <BRepOffsetAPI_MakePipeShell.hxx>
#include <BRepOffsetAPI_MakeThickSolid.hxx>
#include <BRepOffsetAPI_ThruSections.hxx>
#include <BRepPrimAPI_MakeBox.hxx>
#include <BRepPrimAPI_MakeCone.hxx>
#include <BRepPrimAPI_MakeCylinder.hxx>
#include <BRepPrimAPI_MakePrism.hxx>
#include <BRepPrimAPI_MakeRevol.hxx>
#include <BRepPrimAPI_MakeSphere.hxx>
#include <BRepPrimAPI_MakeTorus.hxx>
#include <BRep_Builder.hxx>
#include <BRep_Tool.hxx>
#include <Interface_Static.hxx>
#include <STEPControl_Reader.hxx>
#include <STEPControl_Writer.hxx>
#include <RWStl.hxx>
#include <ShapeFix_Shape.hxx>
#include <ShapeFix_Solid.hxx>
#include <StlAPI_Writer.hxx>
#include <Standard_Failure.hxx>
#include <GProp_GProps.hxx>
#include <Geom_BSplineCurve.hxx>
#include <TColStd_Array1OfInteger.hxx>
#include <TColStd_Array1OfReal.hxx>
#include <TColgp_Array1OfPnt.hxx>
#include <Poly_Triangulation.hxx>
#include <TopExp.hxx>
#include <TopExp_Explorer.hxx>
#include <TopTools_IndexedDataMapOfShapeListOfShape.hxx>
#include <TopTools_IndexedMapOfShape.hxx>
#include <TopTools_ListOfShape.hxx>
#include <TopoDS.hxx>
#include <TopoDS_Compound.hxx>
#include <TopoDS_Edge.hxx>
#include <TopoDS_Face.hxx>
#include <TopoDS_Shell.hxx>
#include <TopoDS_Iterator.hxx>
#include <STEPCAFControl_Reader.hxx>
#include <XCAFApp_Application.hxx>
#include <XCAFDoc_DocumentTool.hxx>
#include <XCAFDoc_ShapeTool.hxx>
#include <XCAFDoc_ColorTool.hxx>
#include <XCAFDoc.hxx>
#include <XCAFDoc_MaterialTool.hxx>
#include <TDataStd_Name.hxx>
#include <TDataStd_NamedData.hxx>
#include <TDataStd_TreeNode.hxx>
#include <TDF_ChildIterator.hxx>
#include <TDF_Tool.hxx>
#include <TCollection_AsciiString.hxx>
#include <TCollection_HAsciiString.hxx>
#include <TColStd_DataMapOfStringInteger.hxx>
#include <TDataStd_DataMapOfStringReal.hxx>
#include <TDataStd_DataMapOfStringString.hxx>
#include <TDataStd_DataMapOfStringByte.hxx>
#include <TDocStd_Document.hxx>
#include <TDF_LabelSequence.hxx>
#include <TopLoc_Location.hxx>
#include <Quantity_ColorRGBA.hxx>
#include <gp.hxx>
#include <gp_Ax3.hxx>
#include <gp_Circ.hxx>
#include <gp_Pln.hxx>
#include <gp_Trsf.hxx>

#include <chrono>
#include <optional>
#include <vector>
#include <stdexcept>
#include <string>

namespace ryukei_occt {

static std::unique_ptr<Shape> wrap(const TopoDS_Shape &s) {
  return std::make_unique<Shape>(s);
}

std::unique_ptr<Shape> make_box(double dx, double dy, double dz) {
  return wrap(BRepPrimAPI_MakeBox(dx, dy, dz).Shape());
}

std::unique_ptr<Shape> make_cylinder(double r, double h) {
  return wrap(BRepPrimAPI_MakeCylinder(r, h).Shape());
}

std::unique_ptr<Shape> make_cone(double r0, double r1, double h) {
  return wrap(BRepPrimAPI_MakeCone(r0, r1, h).Shape());
}

std::unique_ptr<Shape> make_sphere(double r) {
  return wrap(BRepPrimAPI_MakeSphere(r).Shape());
}

std::unique_ptr<Shape> make_torus(double major, double minor) {
  return wrap(BRepPrimAPI_MakeTorus(major, minor).Shape());
}

// m: a row-major 3 x 3 rotation, then the translation.
std::unique_ptr<Shape> placed(const Shape &s, rust::Slice<const double> m) {
  gp_Trsf t;
  t.SetValues(m[0], m[1], m[2], m[9], m[3], m[4], m[5], m[10], m[6], m[7],
              m[8], m[11]);
  return wrap(BRepBuilderAPI_Transform(s.shape, t, true).Shape());
}

std::unique_ptr<Shape> nurbs(const Shape &s) {
  return wrap(BRepBuilderAPI_NurbsConvert(s.shape, true).Shape());
}

std::unique_ptr<Shape> make_compound() {
  TopoDS_Compound c;
  BRep_Builder().MakeCompound(c);
  return wrap(c);
}

void add_to_compound(Shape &compound, const Shape &s) {
  BRep_Builder().Add(compound.shape, s.shape);
}

// One cut with every member of the compound `tools` as a tool, which is
// how OCCT's Boolean Operations take many tools: cutting them one at a
// time would intersect the growing result again at every step.
std::unique_ptr<Shape> cut(const Shape &s, const Shape &tools, bool parallel) {
  return boolean(s, tools, 2, parallel);
}

// `s` united with (op 0), intersected with (1) or minus (2) every solid of
// the compound `tools`, in one boolean with the tools as its tool list.
std::unique_ptr<Shape> boolean(const Shape &s, const Shape &tools, uint32_t op,
                               bool parallel) {
  TopTools_ListOfShape arguments, list;
  arguments.Append(s.shape);
  for (TopoDS_Iterator it(tools.shape); it.More(); it.Next()) {
    list.Append(it.Value());
  }
  BRepAlgoAPI_BooleanOperation bop;
  switch (op) {
  case 0:
    bop.SetOperation(BOPAlgo_FUSE);
    break;
  case 1:
    bop.SetOperation(BOPAlgo_COMMON);
    break;
  case 2:
    bop.SetOperation(BOPAlgo_CUT);
    break;
  default:
    throw std::runtime_error("no such boolean");
  }
  bop.SetArguments(arguments);
  bop.SetTools(list);
  bop.SetRunParallel(parallel);
  bop.Build();
  if (!bop.IsDone() || bop.HasErrors()) {
    throw std::runtime_error("BRepAlgoAPI_BooleanOperation failed");
  }
  return wrap(bop.Shape());
}

// The B-rep's vertex positions (x, y, z flattened), in TopExp's order.
rust::Vec<double> vertices(const Shape &s) {
  TopTools_IndexedMapOfShape map;
  TopExp::MapShapes(s.shape, TopAbs_VERTEX, map);
  rust::Vec<double> out;
  for (int i = 1; i <= map.Extent(); ++i) {
    gp_Pnt p = BRep_Tool::Pnt(TopoDS::Vertex(map(i)));
    out.push_back(p.X());
    out.push_back(p.Y());
    out.push_back(p.Z());
  }
  return out;
}

uint32_t faces(const Shape &s) {
  TopTools_IndexedMapOfShape map;
  TopExp::MapShapes(s.shape, TopAbs_FACE, map);
  return static_cast<uint32_t>(map.Extent());
}

// The face bounded by a profile: `frame` the plane's origin and its x and
// y axes; `sizes` each loop's segment count, the outer loop first (and
// counterclockwise), then holes (clockwise); `segments` six numbers per
// segment: 0 and a line's ends, or 1 and an arc's centre, radius and
// angles (counterclockwise if the second is larger).
static TopoDS_Face profile_face(rust::Slice<const double> frame,
                                rust::Slice<const uint32_t> sizes,
                                rust::Slice<const double> segments) {
  gp_Pnt o(frame[0], frame[1], frame[2]);
  gp_Dir x(frame[3], frame[4], frame[5]);
  gp_Dir y(frame[6], frame[7], frame[8]);
  gp_Dir n = x.Crossed(y);
  auto at = [&](double u, double v) {
    return o.Translated(gp_Vec(x) * u + gp_Vec(y) * v);
  };
  std::optional<BRepBuilderAPI_MakeFace> face;
  size_t k = 0;
  for (uint32_t size : sizes) {
    BRepBuilderAPI_MakeWire wire;
    for (uint32_t i = 0; i < size; ++i, k += 6) {
      const double *s = &segments[k];
      TopoDS_Edge edge;
      if (s[0] == 0.0) {
        edge = BRepBuilderAPI_MakeEdge(at(s[1], s[2]), at(s[3], s[4])).Edge();
      } else {
        gp_Circ circle(gp_Ax2(at(s[1], s[2]), n, x), s[3]);
        if (s[5] > s[4]) {
          edge = BRepBuilderAPI_MakeEdge(circle, s[4], s[5]).Edge();
        } else {
          edge = TopoDS::Edge(
              BRepBuilderAPI_MakeEdge(circle, s[5], s[4]).Edge().Reversed());
        }
      }
      wire.Add(edge);
    }
    if (!wire.IsDone()) {
      throw std::runtime_error("BRepBuilderAPI_MakeWire failed");
    }
    if (!face) {
      face.emplace(gp_Pln(gp_Ax3(o, n, x)), wire.Wire(), true);
    } else {
      face->Add(wire.Wire());
    }
  }
  if (!face || !face->IsDone()) {
    throw std::runtime_error("BRepBuilderAPI_MakeFace failed");
  }
  return face->Face();
}

std::unique_ptr<Shape> extrude(rust::Slice<const double> frame,
                               rust::Slice<const uint32_t> sizes,
                               rust::Slice<const double> segments,
                               rust::Slice<const double> vector) {
  TopoDS_Face face = profile_face(frame, sizes, segments);
  BRepPrimAPI_MakePrism prism(face, gp_Vec(vector[0], vector[1], vector[2]));
  if (!prism.IsDone()) {
    throw std::runtime_error("BRepPrimAPI_MakePrism failed");
  }
  return wrap(prism.Shape());
}

std::unique_ptr<Shape> revolve(rust::Slice<const double> frame,
                               rust::Slice<const uint32_t> sizes,
                               rust::Slice<const double> segments,
                               rust::Slice<const double> axis, double angle) {
  TopoDS_Face face = profile_face(frame, sizes, segments);
  gp_Ax1 a(gp_Pnt(axis[0], axis[1], axis[2]), gp_Dir(axis[3], axis[4], axis[5]));
  BRepPrimAPI_MakeRevol revol(face, a, angle);
  if (!revol.IsDone()) {
    throw std::runtime_error("BRepPrimAPI_MakeRevol failed");
  }
  return wrap(revol.Shape());
}

OcctMesh mesh(const Shape &s, double chord, double angle, bool parallel) {
  // Each call meshes afresh.
  TopoDS_Shape copy = BRepBuilderAPI_Transform(s.shape, gp_Trsf(), true).Shape();
  BRepMesh_IncrementalMesh(copy, chord, false, angle, parallel);
  OcctMesh out;
  for (TopExp_Explorer ex(copy, TopAbs_FACE); ex.More(); ex.Next()) {
    const TopoDS_Face &face = TopoDS::Face(ex.Current());
    TopLoc_Location loc;
    Handle(Poly_Triangulation) tri = BRep_Tool::Triangulation(face, loc);
    if (tri.IsNull()) {
      out.faces_without_mesh += 1;
      continue;
    }
    const gp_Trsf &t = loc.Transformation();
    uint32_t base = static_cast<uint32_t>(out.positions.size() / 3);
    for (int i = 1; i <= tri->NbNodes(); ++i) {
      gp_Pnt p = tri->Node(i).Transformed(t);
      out.positions.push_back(p.X());
      out.positions.push_back(p.Y());
      out.positions.push_back(p.Z());
    }
    bool reversed = face.Orientation() == TopAbs_REVERSED;
    for (int i = 1; i <= tri->NbTriangles(); ++i) {
      int a, b, c;
      tri->Triangle(i).Get(a, b, c);
      if (reversed) {
        std::swap(b, c);
      }
      for (int v : {a, b, c}) {
        out.triangles.push_back(base + static_cast<uint32_t>(v - 1));
      }
    }
  }
  return out;
}

double volume(const Shape &s) {
  GProp_GProps props;
  BRepGProp::VolumeProperties(s.shape, props);
  return props.Mass();
}

double area(const Shape &s) {
  GProp_GProps props;
  BRepGProp::SurfaceProperties(s.shape, props);
  return props.Mass();
}

// To the shell, not the solid: a point inside a solid is at distance 0
// from it.
double distance(const Shape &s, double x, double y, double z) {
  TopoDS_Shape v = BRepBuilderAPI_MakeVertex(gp_Pnt(x, y, z)).Shape();
  TopExp_Explorer shell(s.shape, TopAbs_SHELL);
  BRepExtrema_DistShapeShape d(shell.More() ? shell.Current() : s.shape, v);
  return d.Value();
}

// The edge passing nearest (x, y, z), sampled at 17 points.
static TopoDS_Edge edge_at(const TopoDS_Shape &s, double x, double y,
                           double z) {
  TopoDS_Edge best;
  double least = 1e300;
  for (TopExp_Explorer ex(s, TopAbs_EDGE); ex.More(); ex.Next()) {
    const TopoDS_Edge &e = TopoDS::Edge(ex.Current());
    if (BRep_Tool::Degenerated(e)) {
      continue;
    }
    BRepAdaptor_Curve c(e);
    double t0 = c.FirstParameter(), t1 = c.LastParameter();
    for (int k = 0; k <= 16; k++) {
      double d = c.Value(t0 + (t1 - t0) * k / 16.0).Distance(gp_Pnt(x, y, z));
      if (d < least) {
        least = d;
        best = e;
      }
    }
  }
  if (best.IsNull()) {
    throw std::runtime_error("no edge");
  }
  return best;
}

// Of the faces either side of `e`, the one nearest (x, y, z).
static TopoDS_Face face_at(const TopoDS_Shape &s, const TopoDS_Edge &e,
                           double x, double y, double z) {
  TopTools_IndexedDataMapOfShapeListOfShape map;
  TopExp::MapShapesAndAncestors(s, TopAbs_EDGE, TopAbs_FACE, map);
  TopoDS_Face best;
  double least = 1e300;
  TopoDS_Vertex v = BRepBuilderAPI_MakeVertex(gp_Pnt(x, y, z));
  for (const TopoDS_Shape &f : map.FindFromKey(e)) {
    BRepExtrema_DistShapeShape d(v, f);
    if (d.IsDone() && d.Value() < least) {
      least = d.Value();
      best = TopoDS::Face(f);
    }
  }
  if (best.IsNull()) {
    throw std::runtime_error("no face");
  }
  return best;
}

// edges: a point on or near each edge (x, y, z flattened); radii: one
// each.
std::unique_ptr<Shape> fillet(const Shape &s, rust::Slice<const double> edges,
                              rust::Slice<const double> radii) {
  try {
    BRepFilletAPI_MakeFillet mk(s.shape);
    for (size_t i = 0; i < radii.size(); i++) {
      mk.Add(radii[i], edge_at(s.shape, edges[3 * i], edges[3 * i + 1],
                               edges[3 * i + 2]));
    }
    mk.Build();
    if (!mk.IsDone()) {
      throw std::runtime_error("BRepFilletAPI_MakeFillet failed");
    }
    return wrap(mk.Shape());
  } catch (const Standard_Failure &e) {
    throw std::runtime_error(std::string("BRepFilletAPI_MakeFillet: ") +
                             e.GetMessageString());
  }
}

// modes: 0 equal (sizes[2i] each way), 1 two distances (sizes[2i] on the
// face nearest faces[3i..], sizes[2i + 1] on the other), 2 distance and
// angle in radians (from the face nearest faces[3i..]).
std::unique_ptr<Shape> chamfer(const Shape &s, rust::Slice<const double> edges,
                               rust::Slice<const uint32_t> modes,
                               rust::Slice<const double> sizes,
                               rust::Slice<const double> faces) {
  try {
    BRepFilletAPI_MakeChamfer mk(s.shape);
    for (size_t i = 0; i < modes.size(); i++) {
      TopoDS_Edge e =
          edge_at(s.shape, edges[3 * i], edges[3 * i + 1], edges[3 * i + 2]);
      double a = sizes[2 * i], b = sizes[2 * i + 1];
      if (modes[i] == 0) {
        mk.Add(a, e);
        continue;
      }
      TopoDS_Face f =
          face_at(s.shape, e, faces[3 * i], faces[3 * i + 1], faces[3 * i + 2]);
      if (modes[i] == 1) {
        mk.Add(a, b, e, f);
      } else {
        mk.AddDA(a, b, e, f);
      }
    }
    mk.Build();
    if (!mk.IsDone()) {
      throw std::runtime_error("BRepFilletAPI_MakeChamfer failed");
    }
    return wrap(mk.Shape());
  } catch (const Standard_Failure &e) {
    throw std::runtime_error(std::string("BRepFilletAPI_MakeChamfer: ") +
                             e.GetMessageString());
  }
}

// Every root of the STEP file at `path`, as one shape, through
// STEPControl_Reader, then ShapeFix_Shape if `fix`.
std::unique_ptr<Shape> step_read(rust::Str path, bool fix) {
  try {
    STEPControl_Reader reader;
    std::string p(path);
    if (reader.ReadFile(p.c_str()) != IFSelect_RetDone) {
      throw std::runtime_error("STEPControl_Reader could not read " + p);
    }
    reader.TransferRoots();
    TopoDS_Shape shape = reader.OneShape();
    if (fix) {
      ShapeFix_Shape fixer(shape);
      fixer.Perform();
      shape = fixer.Shape();
    }
    return wrap(shape);
  } catch (const Standard_Failure &e) {
    throw std::runtime_error(std::string("STEPControl_Reader: ") +
                             e.GetMessageString());
  }
}

// The shape written to `path` as AP242 (or AP214) through
// STEPControl_Writer.
void step_write(const Shape &s, rust::Str path, bool ap242) {
  try {
    Interface_Static::SetCVal("write.step.schema", ap242 ? "AP242DIS" : "AP214IS");
    STEPControl_Writer writer;
    if (writer.Transfer(s.shape, STEPControl_AsIs) != IFSelect_RetDone) {
      throw std::runtime_error("STEPControl_Writer could not transfer");
    }
    std::string p(path);
    if (writer.Write(p.c_str()) != IFSelect_RetDone) {
      throw std::runtime_error("STEPControl_Writer could not write " + p);
    }
  } catch (const Standard_Failure &e) {
    throw std::runtime_error(std::string("STEPControl_Writer: ") +
                             e.GetMessageString());
  }
}

// The STL file at `path` through RWStl::ReadFile, coincident vertices
// welded: positions and triangles as position indices.
OcctMesh stl_read(rust::Str path) {
  try {
    std::string p(path);
    Handle(Poly_Triangulation) t = RWStl::ReadFile(p.c_str());
    if (t.IsNull()) {
      throw std::runtime_error("RWStl could not read " + p);
    }
    OcctMesh out;
    for (Standard_Integer i = 1; i <= t->NbNodes(); ++i) {
      gp_Pnt q = t->Node(i);
      out.positions.push_back(q.X());
      out.positions.push_back(q.Y());
      out.positions.push_back(q.Z());
    }
    for (Standard_Integer i = 1; i <= t->NbTriangles(); ++i) {
      Standard_Integer a, b, c;
      t->Triangle(i).Get(a, b, c);
      out.triangles.push_back(uint32_t(a - 1));
      out.triangles.push_back(uint32_t(b - 1));
      out.triangles.push_back(uint32_t(c - 1));
    }
    out.faces_without_mesh = 0;
    return out;
  } catch (const Standard_Failure &e) {
    throw std::runtime_error(std::string("RWStl: ") + e.GetMessageString());
  }
}

// A copy of the shape meshed at an absolute chord and written to `path`
// as binary STL: the triangles written, and the seconds BRepMesh and
// StlAPI_Writer took together (the copy left out).
rust::Vec<double> mesh_stl(const Shape &s, double chord, double angle,
                           bool parallel, rust::Str path) {
  try {
    TopoDS_Shape copy =
        BRepBuilderAPI_Transform(s.shape, gp_Trsf(), true).Shape();
    std::string p(path);
    auto start = std::chrono::steady_clock::now();
    BRepMesh_IncrementalMesh(copy, chord, false, angle, parallel);
    StlAPI_Writer writer;
    writer.ASCIIMode() = Standard_False;
    if (!writer.Write(copy, p.c_str())) {
      throw std::runtime_error("StlAPI_Writer could not write " + p);
    }
    std::chrono::duration<double> took =
        std::chrono::steady_clock::now() - start;
    double triangles = 0;
    for (TopExp_Explorer ex(copy, TopAbs_FACE); ex.More(); ex.Next()) {
      TopLoc_Location loc;
      Handle(Poly_Triangulation) tri =
          BRep_Tool::Triangulation(TopoDS::Face(ex.Current()), loc);
      if (!tri.IsNull()) {
        triangles += tri->NbTriangles();
      }
    }
    rust::Vec<double> out;
    out.push_back(triangles);
    out.push_back(took.count());
    return out;
  } catch (const Standard_Failure &e) {
    throw std::runtime_error(std::string("BRepMesh or StlAPI_Writer: ") +
                             e.GetMessageString());
  }
}

// Each solid of the shape, in OCCT's order: volume, area, face count.
rust::Vec<double> solid_props(const Shape &s) {
  rust::Vec<double> out;
  for (TopExp_Explorer x(s.shape, TopAbs_SOLID); x.More(); x.Next()) {
    GProp_GProps v, a;
    BRepGProp::VolumeProperties(x.Current(), v);
    BRepGProp::SurfaceProperties(x.Current(), a);
    TopTools_IndexedMapOfShape faces;
    TopExp::MapShapes(x.Current(), TopAbs_FACE, faces);
    out.push_back(v.Mass());
    out.push_back(a.Mass());
    out.push_back(double(faces.Extent()));
  }
  return out;
}

// A clamped B-spline curve from its encoding: degree, distinct knots,
// their multiplicities, poles (x, y, z flattened) and weights (empty for
// a polynomial curve). `at` walks `data`; `spec` gives the counts.
static Handle(Geom_BSplineCurve) bspline(rust::Slice<const uint32_t> spec,
                                         size_t &s, rust::Slice<const double> data,
                                         size_t &at) {
  const int degree = int(spec[s]), nk = int(spec[s + 1]), np = int(spec[s + 2]);
  const bool rational = spec[s + 3] != 0;
  s += 4;
  TColStd_Array1OfReal knots(1, nk);
  TColStd_Array1OfInteger mults(1, nk);
  for (int i = 1; i <= nk; ++i) {
    knots(i) = data[at++];
  }
  for (int i = 1; i <= nk; ++i) {
    mults(i) = int(data[at++]);
  }
  TColgp_Array1OfPnt poles(1, np);
  for (int i = 1; i <= np; ++i) {
    poles(i) = gp_Pnt(data[at], data[at + 1], data[at + 2]);
    at += 3;
  }
  if (!rational) {
    return new Geom_BSplineCurve(poles, knots, mults, degree);
  }
  TColStd_Array1OfReal weights(1, np);
  for (int i = 1; i <= np; ++i) {
    weights(i) = data[at++];
  }
  return new Geom_BSplineCurve(poles, weights, knots, mults, degree);
}

// `count` curves from the encoding, joined end to end into one wire.
static TopoDS_Wire wire_of(uint32_t count, rust::Slice<const uint32_t> spec,
                           size_t &s, rust::Slice<const double> data,
                           size_t &at) {
  BRepBuilderAPI_MakeWire w;
  for (uint32_t k = 0; k < count; ++k) {
    w.Add(BRepBuilderAPI_MakeEdge(bspline(spec, s, data, at)).Edge());
  }
  if (!w.IsDone()) {
    throw std::runtime_error("the curves don't make a wire");
  }
  return w.Wire();
}

// A loft through sections, BRepOffsetAPI_ThruSections as a solid, smooth
// (not ruled). `sizes`: the number of sections, then each section's
// number of curves; `spec` and `data` the curves in order.
std::unique_ptr<Shape> thru_sections(rust::Slice<const uint32_t> sizes,
                                     rust::Slice<const uint32_t> spec,
                                     rust::Slice<const double> data) {
  try {
    BRepOffsetAPI_ThruSections loft(Standard_True, Standard_False);
    size_t s = 0, at = 0;
    for (uint32_t k = 0; k < sizes[0]; ++k) {
      loft.AddWire(wire_of(sizes[1 + k], spec, s, data, at));
    }
    loft.Build();
    if (!loft.IsDone()) {
      throw std::runtime_error("BRepOffsetAPI_ThruSections failed");
    }
    return wrap(loft.Shape());
  } catch (const Standard_Failure &e) {
    throw std::runtime_error(std::string("ThruSections: ") + e.GetMessageString());
  }
}

// A profile swept along a spine, BRepOffsetAPI_MakePipeShell made solid:
// `sizes` the profile's and the spine's curve counts; `binormal` empty
// for the corrected Frenet frame (OCCT's nearest to rotation-minimizing),
// else a fixed binormal direction.
std::unique_ptr<Shape> pipe_shell(rust::Slice<const uint32_t> sizes,
                                  rust::Slice<const uint32_t> spec,
                                  rust::Slice<const double> data,
                                  rust::Slice<const double> binormal) {
  try {
    size_t s = 0, at = 0;
    TopoDS_Wire profile = wire_of(sizes[0], spec, s, data, at);
    TopoDS_Wire spine = wire_of(sizes[1], spec, s, data, at);
    BRepOffsetAPI_MakePipeShell pipe(spine);
    if (binormal.empty()) {
      pipe.SetMode(Standard_False);
    } else {
      pipe.SetMode(gp_Dir(binormal[0], binormal[1], binormal[2]));
    }
    pipe.Add(profile);
    pipe.Build();
    if (!pipe.IsDone() || !pipe.MakeSolid()) {
      throw std::runtime_error("BRepOffsetAPI_MakePipeShell failed");
    }
    return wrap(pipe.Shape());
  } catch (const Standard_Failure &e) {
    throw std::runtime_error(std::string("MakePipeShell: ") + e.GetMessageString());
  }
}

// The solid with every face moved `d` along its outward normal,
// BRepOffsetAPI_MakeOffsetShape by join with arcs at opening edges, as
// ryukei rolls a ball there.
std::unique_ptr<Shape> offset_shape(const Shape &s, double d) {
  try {
    BRepOffsetAPI_MakeOffsetShape offset;
    offset.PerformByJoin(s.shape, d, 1e-7, BRepOffset_Skin, Standard_False,
                         Standard_False, GeomAbs_Arc);
    if (!offset.IsDone()) {
      throw std::runtime_error("BRepOffsetAPI_MakeOffsetShape failed");
    }
    return wrap(offset.Shape());
  } catch (const Standard_Failure &e) {
    throw std::runtime_error(std::string("MakeOffsetShape: ") + e.GetMessageString());
  }
}

// A sheet (the first shell of `s`) thickened by `d` along its faces'
// normals (against them for a negative `d`), BRepOffset_MakeOffset in
// thickening mode, by join with arcs at opening edges, as ryukei rolls a
// ball there: the solid between the sheet and its offset, walled along
// its free edges.
std::unique_ptr<Shape> thicken_sheet(const Shape &s, double d) {
  try {
    TopExp_Explorer ex(s.shape, TopAbs_SHELL);
    if (!ex.More()) {
      throw std::runtime_error("no shell");
    }
    BRepOffset_MakeOffset offset;
    offset.Initialize(ex.Current(), d, 1e-7, BRepOffset_Skin, Standard_False,
                      Standard_False, GeomAbs_Arc, Standard_True);
    offset.MakeOffsetShape();
    if (!offset.IsDone()) {
      throw std::runtime_error("BRepOffset_MakeOffset failed");
    }
    return wrap(offset.Shape());
  } catch (const Standard_Failure &e) {
    throw std::runtime_error(std::string("MakeOffset: ") + e.GetMessageString());
  }
}

// The edge of `s` nearest (x, y, z), and a face it bounds.
static std::pair<TopoDS_Edge, TopoDS_Face> nearest_edge(const TopoDS_Shape &s,
                                                        double x, double y,
                                                        double z) {
  TopoDS_Vertex v = BRepBuilderAPI_MakeVertex(gp_Pnt(x, y, z));
  TopTools_IndexedDataMapOfShapeListOfShape faces;
  TopExp::MapShapesAndAncestors(s, TopAbs_EDGE, TopAbs_FACE, faces);
  TopoDS_Edge best;
  double least = 1e300;
  for (int i = 1; i <= faces.Extent(); ++i) {
    BRepExtrema_DistShapeShape d(v, faces.FindKey(i));
    if (d.IsDone() && d.Value() < least) {
      least = d.Value();
      best = TopoDS::Edge(faces.FindKey(i));
    }
  }
  if (best.IsNull() || faces.FindFromKey(best).IsEmpty()) {
    throw std::runtime_error("no edge with a face");
  }
  return {best, TopoDS::Face(faces.FindFromKey(best).First())};
}

// A fill with BRepFill_Filling: for each point of `tangent` (x, y, z
// flattened) the edge of `s` nearest it, met tangentially (G1) on its
// face, then `count` curves from the encoding scaled by `scale` about the
// origin (OCCT's STEP reader works in millimetres), met in position (C0),
// in that order round the boundary. Returns the face's area, OCCT's G0 and
// G1 errors, and the seconds Build took.
rust::Vec<double> filling(const Shape &s, rust::Slice<const double> tangent,
                          rust::Slice<const uint32_t> spec,
                          rust::Slice<const double> data, uint32_t count,
                          double scale) {
  try {
    BRepFill_Filling fill;
    for (size_t k = 0; k + 2 < tangent.size(); k += 3) {
      auto [edge, face] =
          nearest_edge(s.shape, tangent[k], tangent[k + 1], tangent[k + 2]);
      fill.Add(edge, face, GeomAbs_G1, Standard_True);
    }
    size_t at_spec = 0, at = 0;
    for (uint32_t k = 0; k < count; ++k) {
      Handle(Geom_BSplineCurve) c = bspline(spec, at_spec, data, at);
      c->Scale(gp::Origin(), scale);
      TopoDS_Edge e = BRepBuilderAPI_MakeEdge(c).Edge();
      fill.Add(e, GeomAbs_C0, Standard_True);
    }
    auto t0 = std::chrono::steady_clock::now();
    fill.Build();
    double secs = std::chrono::duration<double>(
                      std::chrono::steady_clock::now() - t0)
                      .count();
    if (!fill.IsDone()) {
      throw std::runtime_error("BRepFill_Filling failed");
    }
    GProp_GProps props;
    BRepGProp::SurfaceProperties(fill.Face(), props);
    rust::Vec<double> out;
    out.push_back(props.Mass());
    out.push_back(fill.G0Error());
    out.push_back(fill.G1Error());
    out.push_back(secs);
    return out;
  } catch (const Standard_Failure &e) {
    throw std::runtime_error(std::string("Filling: ") + e.GetMessageString());
  }
}

// The face of `s` nearest (x, y, z).
static TopoDS_Face nearest_face(const TopoDS_Shape &s, double x, double y,
                                double z) {
  TopoDS_Vertex v = BRepBuilderAPI_MakeVertex(gp_Pnt(x, y, z));
  TopoDS_Face best;
  double least = 1e300;
  for (TopExp_Explorer ex(s, TopAbs_FACE); ex.More(); ex.Next()) {
    BRepExtrema_DistShapeShape d(v, ex.Current());
    if (d.IsDone() && d.Value() < least) {
      least = d.Value();
      best = TopoDS::Face(ex.Current());
    }
  }
  if (best.IsNull()) {
    throw std::runtime_error("no face");
  }
  return best;
}

// The solid hollowed to `thickness` with the faces nearest `open` (x, y,
// z flattened) removed, BRepOffsetAPI_MakeThickSolid by join, inwards
// (OCCT's offset is negative inwards).
std::unique_ptr<Shape> thick_solid(const Shape &s, rust::Slice<const double> open,
                                   double thickness) {
  try {
    TopTools_ListOfShape faces;
    for (size_t k = 0; k + 2 < open.size(); k += 3) {
      faces.Append(nearest_face(s.shape, open[k], open[k + 1], open[k + 2]));
    }
    BRepOffsetAPI_MakeThickSolid thick;
    thick.MakeThickSolidByJoin(s.shape, faces, -thickness, 1e-7, BRepOffset_Skin,
                               Standard_False, Standard_False, GeomAbs_Arc);
    if (!thick.IsDone()) {
      throw std::runtime_error("BRepOffsetAPI_MakeThickSolid failed");
    }
    return wrap(thick.Shape());
  } catch (const Standard_Failure &e) {
    throw std::runtime_error(std::string("MakeThickSolid: ") + e.GetMessageString());
  }
}

// Where the faces of `a` and `b` nearest `pa` and `pb` meet,
// BRepAlgoAPI_Section of the two faces (OCCT's booleans' intersection;
// GeomAPI_IntSS on the bare rational surfaces gave curves off them): each
// edge's curve sampled at `samples + 1` parameters over its range, after
// the number of edges, each with its point count.
rust::Vec<double> intersect_faces(const Shape &a, rust::Slice<const double> pa,
                                  const Shape &b, rust::Slice<const double> pb,
                                  uint32_t samples) {
  try {
    TopoDS_Face fa = nearest_face(a.shape, pa[0], pa[1], pa[2]);
    TopoDS_Face fb = nearest_face(b.shape, pb[0], pb[1], pb[2]);
    BRepAlgoAPI_Section section(fa, fb, Standard_False);
    section.Approximation(Standard_True);
    section.Build();
    if (!section.IsDone() || section.HasErrors()) {
      throw std::runtime_error("BRepAlgoAPI_Section failed");
    }
    rust::Vec<double> out;
    std::vector<TopoDS_Edge> edges;
    for (TopExp_Explorer ex(section.Shape(), TopAbs_EDGE); ex.More(); ex.Next()) {
      edges.push_back(TopoDS::Edge(ex.Current()));
    }
    out.push_back(double(edges.size()));
    for (const TopoDS_Edge &e : edges) {
      BRepAdaptor_Curve c(e);
      double t0 = c.FirstParameter(), t1 = c.LastParameter();
      out.push_back(double(samples + 1));
      for (uint32_t k = 0; k <= samples; ++k) {
        gp_Pnt q = c.Value(t0 + (t1 - t0) * k / samples);
        out.push_back(q.X());
        out.push_back(q.Y());
        out.push_back(q.Z());
      }
    }
    return out;
  } catch (const Standard_Failure &e) {
    throw std::runtime_error(std::string("BRepAlgoAPI_Section: ") + e.GetMessageString());
  }
}

// Every face of `s` sewn by BRepBuilderAPI_Sewing within `tolerance` (in
// the shape's units), as OCCT sews a surface model: each closed shell
// made a solid facing out (ShapeFix_Solid::SolidFromShell), open shells
// and faces sewing left alone kept as they are, all in one compound.
std::unique_ptr<Shape> sew(const Shape &s, double tolerance) {
  try {
    BRepBuilderAPI_Sewing sewing(tolerance);
    for (TopExp_Explorer x(s.shape, TopAbs_FACE); x.More(); x.Next()) {
      sewing.Add(x.Current());
    }
    sewing.Perform();
    const TopoDS_Shape sewn = sewing.SewedShape();
    BRep_Builder b;
    TopoDS_Compound out;
    b.MakeCompound(out);
    for (TopExp_Explorer x(sewn, TopAbs_SHELL); x.More(); x.Next()) {
      const TopoDS_Shell &shell = TopoDS::Shell(x.Current());
      if (BRep_Tool::IsClosed(shell)) {
        ShapeFix_Solid fix;
        b.Add(out, fix.SolidFromShell(shell));
      } else {
        b.Add(out, shell);
      }
    }
    for (TopExp_Explorer x(sewn, TopAbs_FACE, TopAbs_SHELL); x.More(); x.Next()) {
      b.Add(out, x.Current());
    }
    return wrap(out);
  } catch (const Standard_Failure &e) {
    throw std::runtime_error(std::string("BRepBuilderAPI_Sewing: ") +
                             e.GetMessageString());
  }
}

std::unique_ptr<Shape> split(const Shape &s, const Shape &tools) {
  try {
    TopTools_ListOfShape arguments, list;
    arguments.Append(s.shape);
    for (TopoDS_Iterator it(tools.shape); it.More(); it.Next()) {
      list.Append(it.Value());
    }
    BRepAlgoAPI_Splitter splitter;
    splitter.SetArguments(arguments);
    splitter.SetTools(list);
    splitter.Build();
    if (!splitter.IsDone() || splitter.HasErrors()) {
      throw std::runtime_error("BRepAlgoAPI_Splitter failed");
    }
    return wrap(splitter.Shape());
  } catch (const Standard_Failure &e) {
    throw std::runtime_error(std::string("BRepAlgoAPI_Splitter: ") +
                             e.GetMessageString());
  }
}

rust::Vec<double> face_areas(const Shape &s) {
  rust::Vec<double> out;
  TopTools_IndexedMapOfShape faces;
  TopExp::MapShapes(s.shape, TopAbs_FACE, faces);
  for (int i = 1; i <= faces.Extent(); i++) {
    GProp_GProps a;
    BRepGProp::SurfaceProperties(faces(i), a);
    out.push_back(a.Mass());
  }
  return out;
}

// Faces of `s` drafted by `angle` from `pull` about the plane through
// neutral[0..3] square to neutral[3..6], with BRepOffsetAPI_DraftAngle
// (its Flag on: tangent faces join the draft). The faces are those
// nearest each point of `faces` (x, y, z flattened), or with `cylinders`
// every cylindrical face. `seconds` is the time Add and Build took,
// leaving out finding the faces (nearest_face is quadratic in the count).
std::unique_ptr<Shape> draft_angle(const Shape &s, rust::Slice<const double> faces,
                                   bool cylinders, rust::Slice<const double> pull,
                                   double angle, rust::Slice<const double> neutral,
                                   double &seconds) {
  try {
    std::vector<TopoDS_Face> chosen;
    if (cylinders) {
      for (TopExp_Explorer ex(s.shape, TopAbs_FACE); ex.More(); ex.Next()) {
        TopoDS_Face f = TopoDS::Face(ex.Current());
        if (BRepAdaptor_Surface(f).GetType() == GeomAbs_Cylinder) {
          chosen.push_back(f);
        }
      }
    } else {
      for (size_t k = 0; k + 2 < faces.size(); k += 3) {
        chosen.push_back(nearest_face(s.shape, faces[k], faces[k + 1], faces[k + 2]));
      }
    }
    gp_Dir dir(pull[0], pull[1], pull[2]);
    gp_Pln plane(gp_Pnt(neutral[0], neutral[1], neutral[2]),
                 gp_Dir(neutral[3], neutral[4], neutral[5]));
    auto start = std::chrono::steady_clock::now();
    BRepOffsetAPI_DraftAngle draft(s.shape);
    for (const TopoDS_Face &f : chosen) {
      draft.Add(f, dir, angle, plane, Standard_True);
      if (!draft.AddDone()) {
        throw std::runtime_error("BRepOffsetAPI_DraftAngle refused a face");
      }
    }
    draft.Build();
    seconds = std::chrono::duration<double>(std::chrono::steady_clock::now() - start).count();
    if (!draft.IsDone()) {
      throw std::runtime_error("BRepOffsetAPI_DraftAngle failed");
    }
    return wrap(draft.Shape());
  } catch (const Standard_Failure &e) {
    throw std::runtime_error(std::string("DraftAngle: ") + e.GetMessageString());
  }
}

// The solid with the faces nearest each point of `faces` (x, y, z
// flattened), or with `select` 1 every cylindrical face and 2 every face
// that isn't a plane, removed and the
// gaps healed by BRepAlgoAPI_Defeaturing (neighbours extended to close
// them). `seconds` is the time AddFacesToRemove and Build took, leaving
// out finding the faces.
std::unique_ptr<Shape> defeature(const Shape &s, rust::Slice<const double> faces,
                                 uint32_t select, double &seconds) {
  try {
    std::vector<TopoDS_Face> chosen;
    if (select != 0) {
      for (TopExp_Explorer ex(s.shape, TopAbs_FACE); ex.More(); ex.Next()) {
        TopoDS_Face f = TopoDS::Face(ex.Current());
        GeomAbs_SurfaceType t = BRepAdaptor_Surface(f).GetType();
        if (select == 1 ? t == GeomAbs_Cylinder : t != GeomAbs_Plane) {
          chosen.push_back(f);
        }
      }
    } else {
      for (size_t k = 0; k + 2 < faces.size(); k += 3) {
        chosen.push_back(nearest_face(s.shape, faces[k], faces[k + 1], faces[k + 2]));
      }
    }
    auto start = std::chrono::steady_clock::now();
    BRepAlgoAPI_Defeaturing df;
    df.SetShape(s.shape);
    for (const TopoDS_Face &f : chosen) {
      df.AddFaceToRemove(f);
    }
    df.SetRunParallel(Standard_False);
    df.SetToFillHistory(Standard_False);
    df.Build();
    seconds = std::chrono::duration<double>(std::chrono::steady_clock::now() - start).count();
    if (!df.IsDone() || df.HasErrors()) {
      throw std::runtime_error("BRepAlgoAPI_Defeaturing failed");
    }
    return wrap(df.Shape());
  } catch (const Standard_Failure &e) {
    throw std::runtime_error(std::string("Defeaturing: ") + e.GetMessageString());
  }
}

// The faces nearest each point of `faces` moved along their normals by
// their own `distances`, the rest at zero, with BRepOffset_MakeOffset
// (SetOffsetOnFace, joined by intersection: the faces' neighbours extend
// or trim to the moved faces, as a tweak's edges close).
std::unique_ptr<Shape> offset_on_faces(const Shape &s, rust::Slice<const double> faces,
                                       rust::Slice<const double> distances) {
  try {
    BRepOffset_MakeOffset offset;
    offset.Initialize(s.shape, 0.0, 1e-7, BRepOffset_Skin, Standard_False,
                      Standard_False, GeomAbs_Intersection, Standard_False);
    for (size_t k = 0; k < distances.size(); ++k) {
      offset.SetOffsetOnFace(
          nearest_face(s.shape, faces[3 * k], faces[3 * k + 1], faces[3 * k + 2]),
          distances[k]);
    }
    offset.MakeOffsetShape();
    if (!offset.IsDone()) {
      throw std::runtime_error("BRepOffset_MakeOffset failed");
    }
    return wrap(offset.Shape());
  } catch (const Standard_Failure &e) {
    throw std::runtime_error(std::string("MakeOffset: ") + e.GetMessageString());
  }
}

// The outward normal of the face of `s` nearest (x, y, z), at the point
// of its surface nearest that point: three numbers, or none where the
// projection or the normal fails.
rust::Vec<double> face_normal(const Shape &s, double x, double y, double z) {
  rust::Vec<double> out;
  TopoDS_Face f = nearest_face(s.shape, x, y, z);
  Handle(Geom_Surface) surface = BRep_Tool::Surface(f);
  GeomAPI_ProjectPointOnSurf proj(gp_Pnt(x, y, z), surface);
  if (proj.NbPoints() == 0) {
    return out;
  }
  double u, v;
  proj.LowerDistanceParameters(u, v);
  GeomLProp_SLProps props(surface, u, v, 1, 1e-9);
  if (!props.IsNormalDefined()) {
    return out;
  }
  gp_Dir n = props.Normal();
  if (f.Orientation() == TopAbs_REVERSED) {
    n.Reverse();
  }
  out.push_back(n.X());
  out.push_back(n.Y());
  out.push_back(n.Z());
  return out;
}

rust::Vec<double> hlr(const Shape &s, rust::Slice<const double> view) {
  try {
    gp_Ax2 frame(gp::Origin(), gp_Dir(view[0], view[1], view[2]),
                 gp_Dir(view[3], view[4], view[5]));
    auto start = std::chrono::steady_clock::now();
    Handle(HLRBRep_Algo) algo = new HLRBRep_Algo();
    algo->Add(s.shape);
    algo->Projector(HLRAlgo_Projector(frame));
    algo->Update();
    algo->Hide();
    HLRBRep_HLRToShape out(algo);
    TopoDS_Shape parts[6] = {
        out.VCompound(),  out.Rg1LineVCompound(), out.OutLineVCompound(),
        out.HCompound(),  out.Rg1LineHCompound(), out.OutLineHCompound()};
    double seconds = std::chrono::duration<double>(
                         std::chrono::steady_clock::now() - start)
                         .count();
    // Each compound's length edge by edge: HLRBRep_HLRToShape can give
    // edges with no 3D curve, on which BRepGProp::LinearProperties
    // crashes (a filleted box's smooth lines), so a missing curve is
    // built from the edge's pcurve first, and an edge with none at all
    // is skipped.
    rust::Vec<double> r;
    for (const TopoDS_Shape &p : parts) {
      double length = 0.0;
      if (!p.IsNull()) {
        for (TopExp_Explorer ex(p, TopAbs_EDGE); ex.More(); ex.Next()) {
          const TopoDS_Edge &e = TopoDS::Edge(ex.Current());
          Standard_Real f, l;
          Handle(Geom_Curve) c = BRep_Tool::Curve(e, f, l);
          if (c.IsNull()) {
            BRepLib::BuildCurve3d(e);
            c = BRep_Tool::Curve(e, f, l);
          }
          if (c.IsNull()) {
            continue;
          }
          GeomAdaptor_Curve a(c, f, l);
          length += GCPnts_AbscissaPoint::Length(a);
        }
      }
      r.push_back(length);
    }
    r.push_back(seconds);
    return r;
  } catch (const Standard_Failure &e) {
    throw std::runtime_error(std::string("HLRBRep_Algo: ") +
                             e.GetMessageString());
  }
}

// One solid (kind 0) or face (kind 1): its centroid, and its surface
// colour as XDE gives it (sRGB and alpha; none: -1).
static void record(rust::Vec<double>& out, double kind, const TopoDS_Shape& s,
                   const Quantity_ColorRGBA* col) {
  GProp_GProps g;
  if (kind == 0.) BRepGProp::VolumeProperties(s, g);
  else BRepGProp::SurfaceProperties(s, g);
  gp_Pnt c = g.CentreOfMass();
  Standard_Real r = -1., gr = -1., b = -1.;
  if (col) col->GetRGB().Values(r, gr, b, Quantity_TOC_sRGB);
  for (double x : {kind, c.X(), c.Y(), c.Z(), r, gr, b, col ? double(col->Alpha()) : -1.})
    out.push_back(x);
}

// A label's own surface colour (else its generic one).
static bool colour_of(const Handle(XCAFDoc_ColorTool)& ct, const TDF_Label& l,
                      Quantity_ColorRGBA& col) {
  return ct->GetColor(l, XCAFDoc_ColorSurf, col) || ct->GetColor(l, XCAFDoc_ColorGen, col);
}

// Walks XDE's labels as a reader shows them: a component placed at
// `loc` takes its own colour (an instance colour) over what it places; a
// simple shape's solids take that, else the shape's own colour; a face
// takes its sub-shape label's colour, matched by its TShape. Asking
// GetColor of a located face from the free shapes misses colours XDE
// holds on sub-shape labels.
static void walk(rust::Vec<double>& out, const Handle(XCAFDoc_ShapeTool)& st,
                 const Handle(XCAFDoc_ColorTool)& ct, const TDF_Label& l,
                 const TopLoc_Location& loc, const Quantity_ColorRGBA* inherited) {
  if (st->IsReference(l)) {
    TDF_Label ref;
    st->GetReferredShape(l, ref);
    Quantity_ColorRGBA own;
    const Quantity_ColorRGBA* c = colour_of(ct, l, own) ? &own : inherited;
    walk(out, st, ct, ref, loc * st->GetLocation(l), c);
    return;
  }
  if (st->IsAssembly(l)) {
    TDF_LabelSequence cs;
    st->GetComponents(l, cs);
    for (int i = 1; i <= cs.Length(); i++) walk(out, st, ct, cs(i), loc, inherited);
    return;
  }
  Quantity_ColorRGBA own;
  const Quantity_ColorRGBA* body = inherited ? inherited : (colour_of(ct, l, own) ? &own : nullptr);
  TopoDS_Shape s = st->GetShape(l);
  TDF_LabelSequence subs;
  st->GetSubShapes(l, subs);
  for (TopExp_Explorer x(s, TopAbs_SOLID); x.More(); x.Next()) {
    record(out, 0., x.Current().Moved(loc), body);
    for (TopExp_Explorer f(x.Current(), TopAbs_FACE); f.More(); f.Next()) {
      Quantity_ColorRGBA fc;
      bool has = false;
      for (int i = 1; i <= subs.Length() && !has; i++)
        has = st->GetShape(subs(i)).IsPartner(f.Current()) && colour_of(ct, subs(i), fc);
      record(out, 1., f.Current().Moved(loc), has ? &fc : nullptr);
    }
  }
}

rust::Vec<double> xde_colours(rust::Str path) {
  Handle(XCAFApp_Application) app = XCAFApp_Application::GetApplication();
  Handle(TDocStd_Document) doc;
  app->NewDocument("MDTV-XCAF", doc);
  STEPCAFControl_Reader r;
  r.SetColorMode(Standard_True);
  r.SetNameMode(Standard_True);
  std::string p(path);
  if (r.ReadFile(p.c_str()) != IFSelect_RetDone) throw std::runtime_error("STEP read failed");
  if (!r.Transfer(doc)) throw std::runtime_error("XDE transfer failed");
  Handle(XCAFDoc_ShapeTool) st = XCAFDoc_DocumentTool::ShapeTool(doc->Main());
  Handle(XCAFDoc_ColorTool) ct = XCAFDoc_DocumentTool::ColorTool(doc->Main());
  TDF_LabelSequence roots;
  st->GetFreeShapes(roots);
  rust::Vec<double> out;
  for (int i = 1; i <= roots.Length(); i++) walk(out, st, ct, roots(i), TopLoc_Location(), nullptr);
  app->Close(doc);
  return out;
}

// Every leaf solid of the free shapes at its place in the whole tree,
// with the colour XDE gives that instance: its component colours as
// `walk` composes them, then XDE's own instance colour where it holds
// one (`XCAFDoc_ColorTool::GetInstanceColor`, which reads the styles of
// specified higher usages: an override more than one usage deep).
// Faces aren't recorded.
static void walk_instances(rust::Vec<double>& out, const Handle(XCAFDoc_ShapeTool)& st,
                           const Handle(XCAFDoc_ColorTool)& ct, const TDF_Label& l,
                           const TopLoc_Location& loc, const Quantity_ColorRGBA* inherited) {
  if (st->IsReference(l)) {
    TDF_Label ref;
    st->GetReferredShape(l, ref);
    Quantity_ColorRGBA own;
    const Quantity_ColorRGBA* c = colour_of(ct, l, own) ? &own : inherited;
    walk_instances(out, st, ct, ref, loc * st->GetLocation(l), c);
    return;
  }
  if (st->IsAssembly(l)) {
    TDF_LabelSequence cs;
    st->GetComponents(l, cs);
    for (int i = 1; i <= cs.Length(); i++) walk_instances(out, st, ct, cs(i), loc, inherited);
    return;
  }
  Quantity_ColorRGBA own;
  const Quantity_ColorRGBA* body = inherited ? inherited : (colour_of(ct, l, own) ? &own : nullptr);
  TopoDS_Shape s = st->GetShape(l);
  for (TopExp_Explorer x(s, TopAbs_SOLID); x.More(); x.Next()) {
    TopoDS_Shape placed = x.Current().Moved(loc);
    Quantity_ColorRGBA instance;
    bool has = ct->GetInstanceColor(placed, XCAFDoc_ColorSurf, instance);
    record(out, 0., placed, has ? &instance : body);
  }
}

rust::Vec<double> xde_instance_colours(rust::Str path) {
  Handle(XCAFApp_Application) app = XCAFApp_Application::GetApplication();
  Handle(TDocStd_Document) doc;
  app->NewDocument("MDTV-XCAF", doc);
  STEPCAFControl_Reader r;
  r.SetColorMode(Standard_True);
  r.SetNameMode(Standard_True);
  r.SetSHUOMode(Standard_True);
  std::string p(path);
  if (r.ReadFile(p.c_str()) != IFSelect_RetDone) throw std::runtime_error("STEP read failed");
  if (!r.Transfer(doc)) throw std::runtime_error("XDE transfer failed");
  Handle(XCAFDoc_ShapeTool) st = XCAFDoc_DocumentTool::ShapeTool(doc->Main());
  Handle(XCAFDoc_ColorTool) ct = XCAFDoc_DocumentTool::ColorTool(doc->Main());
  TDF_LabelSequence roots;
  st->GetFreeShapes(roots);
  rust::Vec<double> out;
  for (int i = 1; i <= roots.Length(); i++)
    walk_instances(out, st, ct, roots(i), TopLoc_Location(), nullptr);
  app->Close(doc);
  return out;
}

static std::string ascii(const TCollection_ExtendedString& e) {
  return TCollection_AsciiString(e, '?').ToCString();
}

static std::string hascii(const Handle(TCollection_HAsciiString)& h) {
  return h.IsNull() ? std::string() : std::string(h->ToCString());
}

static void row(rust::Vec<XdeProp>& out, const std::string& label, const std::string& key,
                uint32_t kind, const std::string& text, double number) {
  XdeProp p;
  p.label = rust::String(label);
  p.key = rust::String(key);
  p.kind = kind;
  p.text = rust::String(text);
  p.number = number;
  out.push_back(std::move(p));
}

rust::Vec<XdeProp> xde_properties(rust::Str path) {
  Handle(XCAFApp_Application) app = XCAFApp_Application::GetApplication();
  Handle(TDocStd_Document) doc;
  app->NewDocument("MDTV-XCAF", doc);
  STEPCAFControl_Reader r;
  r.SetNameMode(Standard_True);
  r.SetMatMode(Standard_True);
  r.SetPropsMode(Standard_True);
  std::string p(path);
  if (r.ReadFile(p.c_str()) != IFSelect_RetDone) throw std::runtime_error("STEP read failed");
  if (!r.Transfer(doc)) throw std::runtime_error("XDE transfer failed");
  Handle(XCAFDoc_ShapeTool) st = XCAFDoc_DocumentTool::ShapeTool(doc->Main());
  rust::Vec<XdeProp> out;
  for (TDF_ChildIterator it(st->Label(), Standard_True); it.More(); it.Next()) {
    TDF_Label l = it.Value();
    std::string label;
    Handle(TDataStd_Name) nm;
    if (l.FindAttribute(TDataStd_Name::GetID(), nm)) label = ascii(nm->Get());
    else {
      TCollection_AsciiString e;
      TDF_Tool::Entry(l, e);
      label = e.ToCString();
    }
    Handle(TDataStd_TreeNode) node;
    if (l.FindAttribute(XCAFDoc::MaterialRefGUID(), node) && node->HasFather()) {
      Handle(TCollection_HAsciiString) name, desc, dname, dtype;
      Standard_Real density = 0.;
      if (XCAFDoc_MaterialTool::GetMaterial(node->Father()->Label(), name, desc, density, dname,
                                            dtype))
        row(out, label, hascii(name), 0, hascii(dname) + " " + hascii(dtype), density);
    }
    Handle(TDataStd_NamedData) nd;
    if (!l.FindAttribute(TDataStd_NamedData::GetID(), nd)) continue;
    nd->LoadDeferredData();
    if (nd->HasStrings())
      for (TDataStd_DataMapOfStringString::Iterator i(nd->GetStringsContainer()); i.More(); i.Next())
        row(out, label, ascii(i.Key()), 1, ascii(i.Value()), 0.);
    if (nd->HasIntegers())
      for (TColStd_DataMapOfStringInteger::Iterator i(nd->GetIntegersContainer()); i.More(); i.Next())
        row(out, label, ascii(i.Key()), 2, "", double(i.Value()));
    if (nd->HasReals())
      for (TDataStd_DataMapOfStringReal::Iterator i(nd->GetRealsContainer()); i.More(); i.Next())
        row(out, label, ascii(i.Key()), 3, "", i.Value());
    if (nd->HasBytes())
      for (TDataStd_DataMapOfStringByte::Iterator i(nd->GetBytesContainer()); i.More(); i.Next())
        row(out, label, ascii(i.Key()), 4, "", double(i.Value()));
  }
  app->Close(doc);
  return out;
}

// Every solid's self-interferences by BOPAlgo_ArgumentAnalyzer (self-
// interference mode alone, fuzzy value 0): per result, 14 doubles: the
// solid's index, the check status, then the boxes (x0 y0 z0 x1 y1 z1) of
// its first two faulty shapes, NaN where there is no second.
rust::Vec<double> self_interference(const Shape &s) {
  rust::Vec<double> out;
  auto box = [&](const TopoDS_Shape &x) {
    Bnd_Box b;
    BRepBndLib::Add(x, b);
    double c[6];
    b.Get(c[0], c[1], c[2], c[3], c[4], c[5]);
    for (double v : c) out.push_back(v);
  };
  int k = 0;
  for (TopExp_Explorer e(s.shape, TopAbs_SOLID); e.More(); e.Next(), k++) {
    BOPAlgo_ArgumentAnalyzer a;
    a.SetShape1(e.Current());
    a.ArgumentTypeMode() = Standard_False;
    a.SelfInterMode() = Standard_True;
    a.SmallEdgeMode() = Standard_False;
    a.RebuildFaceMode() = Standard_False;
    a.TangentMode() = Standard_False;
    a.MergeVertexMode() = Standard_False;
    a.MergeEdgeMode() = Standard_False;
    a.ContinuityMode() = Standard_False;
    a.CurveOnSurfaceMode() = Standard_False;
    a.SetFuzzyValue(0.0);
    a.Perform();
    for (BOPAlgo_ListIteratorOfListOfCheckResult it(a.GetCheckResult()); it.More(); it.Next()) {
      const BOPAlgo_CheckResult &c = it.Value();
      out.push_back(double(k));
      out.push_back(double(c.GetCheckStatus()));
      int n = 0;
      for (TopTools_ListIteratorOfListOfShape j(c.GetFaultyShapes1()); j.More() && n < 2; j.Next(), n++) {
        box(j.Value());
      }
      for (; n < 2; n++) {
        for (int i = 0; i < 6; i++) out.push_back(std::nan(""));
      }
    }
  }
  return out;
}

} // namespace ryukei_occt
