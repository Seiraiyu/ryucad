//! Sample files in the shapes the corpus's writers use, for this crate's
//! tests and ryueda's: testcase3's stackup, step and sets (Allegro 17.2,
//! trimmed and quoted).

/// testcase3's shape (Allegro 17.2), trimmed: six copper layers and
/// five dielectrics, the file's layers out of stack order.
pub const STACK_DOC: &str = r#"<IPC-2581 revision="C" xmlns="http://webstds.ipc.org/2581">
  <Ecad name="testcase3">
    <CadHeader units="INCH">
      <Spec name="CU"><General type="MATERIAL"><Property text="COPPER"/></General></Spec>
      <Spec name="FR4"><General type="MATERIAL"><Property/><Property text="FR-4"/></General>
        <Conductor type="CONDUCTIVITY"><Property value="0.0" unit="MHO/CM"/></Conductor>
        <Dielectric type="DIELECTRIC_CONSTANT"><Property value="4.200"/></Dielectric>
        <Dielectric type="LOSS_TANGENT"><Property value="0.020"/></Dielectric></Spec>
      <Spec name="Z50"><Impedance value="50" unit="OHM"/></Spec>
    </CadHeader>
    <CadData>
      <Layer name="TOP" layerFunction="CONDUCTOR" side="TOP" polarity="POSITIVE"/>
      <Layer name="D2" layerFunction="DIELPREG" side="INTERNAL" polarity="POSITIVE"/>
      <Layer name="IS1" layerFunction="SIGNAL" side="INTERNAL" polarity="POSITIVE"/>
      <Layer name="GND" layerFunction="PLANE" side="INTERNAL" polarity="NEGATIVE"/>
      <Layer name="D4" layerFunction="DIELCORE" side="INTERNAL" polarity="POSITIVE"/>
      <Layer name="D6" layerFunction="DIELPREG" side="INTERNAL" polarity="POSITIVE"/>
      <Layer name="IS2" layerFunction="CONDUCTOR" side="INTERNAL" polarity="POSITIVE"/>
      <Layer name="D8" layerFunction="DIELPREG" side="INTERNAL" polarity="POSITIVE"/>
      <Layer name="VCC" layerFunction="PLANE" side="INTERNAL" polarity="POSITIVE"/>
      <Layer name="D10" layerFunction="DIELPREG" side="INTERNAL" polarity="POSITIVE"/>
      <Layer name="BOTTOM" layerFunction="CONDUCTOR" side="BOTTOM" polarity="POSITIVE"/>
      <Layer name="SS_TOP" layerFunction="DOCUMENT" side="TOP" polarity="POSITIVE"/>
      <Layer name="DRILL_1-6" layerFunction="DRILL" side="ALL" polarity="POSITIVE"><Span fromLayer="TOP" toLayer="BOTTOM"/></Layer>
      <Layer name="SMT" layerFunction="SOLDERMASK" side="TOP" polarity="POSITIVE"/>
      <Layer name="KEEP" layerFunction="THIEVING_KEEP_INOUT" side="TOP" polarity="POSITIVE"/>
      <Stackup name="PRIMARY" overallThickness="0.047" tolPlus="0" tolMinus="0" whereMeasured="METAL" stackupStatus="PROPOSED">
        <StackupGroup name="G" thickness="0.047" tolPlus="0" tolMinus="0">
          <StackupLayer layerOrGroupRef="BOTTOM" thickness="0.001" tolPlus="0" tolMinus="0" sequence="11"><SpecRef id="CU"/></StackupLayer>
          <StackupLayer layerOrGroupRef="TOP" thickness="0.001" tolPlus="0" tolMinus="0" sequence="1"><SpecRef id="CU"/></StackupLayer>
          <StackupLayer layerOrGroupRef="D2" thickness="0.008" tolPlus="0" tolMinus="0" sequence="2"><SpecRef id="FR4"/><SpecRef id="Z50"/></StackupLayer>
          <StackupLayer layerOrGroupRef="GND" thickness="0.001" tolPlus="0" tolMinus="0" sequence="3"><SpecRef id="CU"/></StackupLayer>
          <StackupLayer layerOrGroupRef="D4" thickness="0.008" tolPlus="0" tolMinus="0" sequence="4"><SpecRef id="FR4"/></StackupLayer>
          <StackupLayer layerOrGroupRef="IS1" thickness="0.001" tolPlus="0" tolMinus="0" sequence="5.0"><SpecRef id="CU"/></StackupLayer>
          <StackupLayer layerOrGroupRef="D6" thickness="0.008" tolPlus="0" tolMinus="0" sequence="6"><SpecRef id="FR4"/></StackupLayer>
          <StackupLayer layerOrGroupRef="IS2" thickness="0.001" tolPlus="0" tolMinus="0" sequence="7"><SpecRef id="CU"/></StackupLayer>
          <StackupLayer layerOrGroupRef="D8" thickness="0.008" tolPlus="0" tolMinus="0" sequence="8"><SpecRef id="FR4"/></StackupLayer>
          <StackupLayer layerOrGroupRef="VCC" thickness="0.001" tolPlus="0" tolMinus="0" sequence="9"><SpecRef id="CU"/></StackupLayer>
          <StackupLayer layerOrGroupRef="D10" thickness="0.008" tolPlus="0" tolMinus="0" sequence="10"><SpecRef id="FR4"/></StackupLayer>
        </StackupGroup>
      </Stackup>
    </CadData>
  </Ecad>
</IPC-2581>"#;

/// testcase3's step, trimmed: the dictionaries its pins name, a
/// PLCC28, a through-hole connector with its outline, a pad stack, U11
/// on the bottom and J1 with its two drill holes, and a profile with a
/// cutout.
pub fn step_doc() -> String {
    let pins: String = (1..=28)
        .map(|k| {
            format!(
                r#"<Pin number="{k}" type="SURFACE" electricalType="ELECTRICAL"><Location x="0.{:03}" y="0.210"/><StandardPrimitiveRef id="RECTCENTER_2"/></Pin>"#,
                k * 5
            )
        })
        .collect();
    format!(
        r#"<IPC-2581 revision="C" xmlns="http://webstds.ipc.org/2581">
  <Content roleRef="Owner">
    <DictionaryStandard units="INCH">
      <EntryStandard id="RECTCENTER_2"><RectCenter width="0.025" height="0.075"/></EntryStandard>
      <EntryStandard id="RECTCENTER_1"><RectCenter width="0.050" height="0.050"/></EntryStandard>
      <EntryStandard id="CIRCLE_3"><Circle diameter="0.062"/></EntryStandard>
      <EntryStandard id="CIRCLE_9"><Circle diameter="0.090"/></EntryStandard>
    </DictionaryStandard>
    <DictionaryLineDesc units="INCH"><EntryLineDesc id="ROUND_0"><LineDesc lineWidth="0.0" lineEnd="ROUND"/></EntryLineDesc></DictionaryLineDesc>
  </Content>
  <Ecad name="testcase3">
    <CadHeader units="INCH"/>
    <CadData>
      <Layer name="TOP" layerFunction="CONDUCTOR" side="TOP" polarity="POSITIVE"/>
      <Layer name="BOTTOM" layerFunction="CONDUCTOR" side="BOTTOM" polarity="POSITIVE"/>
      <Layer name="DRILL_1-2" layerFunction="DRILL" side="ALL" polarity="POSITIVE"><Span fromLayer="TOP" toLayer="BOTTOM"/></Layer>
      <Step name="test-3_r2.-17_4">
        <PadStackDef name="100C75D">
          <PadstackHoleDef name="PH75" diameter="0.075" platingStatus="PLATED" plusTol="0.0" minusTol="0.0" x="0.0" y="0.0"/>
          <PadstackPadDef layerRef="TOP" padUse="ANTIPAD"><Location x="0.0" y="0.0"/><StandardPrimitiveRef id="CIRCLE_9"/></PadstackPadDef>
          <PadstackPadDef layerRef="TOP" padUse="REGULAR"><Location x="0.0" y="0.0"/><StandardPrimitiveRef id="CIRCLE_3"/></PadstackPadDef>
        </PadStackDef>
        <Datum x="0.0" y="0.0"/>
        <Profile>
          <Polygon><PolyBegin x="0.0" y="-0.250"/><PolyStepSegment x="3.250" y="-0.250"/><PolyStepSegment x="3.250" y="2.0"/><PolyStepSegment x="0.0" y="2.0"/><PolyStepSegment x="0.0" y="-0.250"/></Polygon>
          <Cutout><PolyBegin x="1.0" y="1.0"/><PolyStepCurve x="1.0" y="1.0" centerX="1.050000" centerY="1.0" clockwise="false"/></Cutout>
        </Profile>
        <Package name="ELECTROMECH" type="OTHER" pinOne="1" pinOneOrientation="OTHER" height="0.265">
          <Outline><Polygon><PolyBegin x="-0.300" y="-0.200"/><PolyStepSegment x="0.700" y="-0.200"/><PolyStepSegment x="0.700" y="0.150"/><PolyStepSegment x="-0.300" y="0.150"/><PolyStepSegment x="-0.300" y="-0.200"/></Polygon><LineDescRef id="ROUND_0"/></Outline>
          <PickupPoint x="0.200" y="-0.025"/>
          <AssemblyDrawing><Marking markingUsage="NONE"><Location x="0.1" y="0.0"/><Polyline><PolyBegin x="-0.262" y="0.0"/><PolyStepSegment x="0.0" y="0.0"/><LineDesc lineEnd="ROUND" lineWidth="0.0"/></Polyline></Marking></AssemblyDrawing>
          <LandPattern><Pad><PinRef pin="2"/><Xform rotation="180.000"/><Location x="0.4" y="0.0"/><StandardPrimitiveRef id="RECTCENTER_1"/></Pad></LandPattern>
          <Pin number="1" type="THRU" electricalType="ELECTRICAL"><Location x="0.0" y="0.0"/><StandardPrimitiveRef id="CIRCLE_3"/></Pin>
          <Pin number="2" type="THRU" electricalType="ELECTRICAL"><Location x="0.4" y="0.0"/><StandardPrimitiveRef id="CIRCLE_3"/></Pin>
        </Package>
        <Package name="PLCC28" type="OTHER" pinOne="1" pinOneOrientation="OTHER" height="0.175">{pins}</Package>
        <Component refDes="J1" packageRef="ELECTROMECH" layerRef="TOP" part="ELECTROMECH" mountType="THMT" standoff="0.0" height="0.265"><Location x="0.250" y="1.0"/></Component>
        <Component refDes="U11" packageRef="PLCC28" layerRef="BOTTOM" part="100E151" mountType="SMT" standoff="0.0" height="0.175"><Xform rotation="82.601" mirror="true"/><Location x="1.750" y="1.350"/></Component>
        <LayerFeature layerRef="DRILL_1-2">
          <Set net="GND" geometry="52C31D" componentRef="J1"><Hole name="H109" diameter="0.031" platingStatus="PLATED" plusTol="0.0" minusTol="0.0" x="0.250" y="1.000"/></Set>
          <Set net="VCC" geometry="52C31D" componentRef="J1"><Hole name="H110" diameter="0.031" platingStatus="PLATED" plusTol="0.0" minusTol="0.0" x="0.650" y="1.000"/></Set>
        </LayerFeature>
      </Step>
    </CadData>
  </Ecad>
</IPC-2581>"#
    )
}

/// testcase3's sets, quoted: a teardrop, a track, a via's pad and its
/// hole, a pin's pad, a rotated figure (BeagleBone's), a slot, and
/// two nets.
pub const SETS_DOC: &str = r#"<IPC-2581 revision="C" xmlns="http://webstds.ipc.org/2581">
  <Content roleRef="Owner">
    <DictionaryLineDesc units="INCH"><EntryLineDesc id="ROUND_8"><LineDesc lineWidth="0.008" lineEnd="ROUND"/></EntryLineDesc></DictionaryLineDesc>
    <DictionaryFillDesc units="INCH"><EntryFillDesc id="SOLID_FILL"><FillDesc fillProperty="FILL"/></EntryFillDesc><EntryFillDesc id="HOLLOW"><FillDesc fillProperty="HOLLOW"/></EntryFillDesc></DictionaryFillDesc>
  </Content>
  <Ecad name="testcase3">
    <CadHeader units="INCH"/>
    <CadData>
      <Step name="test-3_r2.-17_4">
        <LogicalNet name="ZEROCROSS"><PinRef pin="13" componentRef="U13"/><PinRef pin="27" componentRef="U14"/></LogicalNet>
        <LogicalNet name="VDD"><PinRef pin="1" componentRef="U13"/></LogicalNet>
        <PhyNetGroup name="AllPhyNets"><PhyNet name="ZEROCROSS"/><PhyNet name="VDD"/></PhyNetGroup>
        <LayerFeature layerRef="TOP">
          <Set><ColorRef id="COLOR_TOP"/></Set>
          <Set net="ZEROCROSS" geometryUsage="TEARDROP">
            <NonstandardAttribute name="FILLET" value="true" type="STRING"/>
            <Features><Location x="0.0" y="0.0"/><Contour><Polygon><PolyBegin x="1.653" y="0.449"/><PolyStepSegment x="1.663" y="0.461"/><PolyStepSegment x="1.650" y="0.476"/><PolyStepSegment x="1.637" y="0.461"/><PolyStepSegment x="1.647" y="0.449"/><PolyStepCurve x="1.653" y="0.449" centerX="1.650000" centerY="0.452000" clockwise="false"/><FillDescRef id="HOLLOW"/></Polygon></Contour></Features>
          </Set>
          <Set net="VDD"><Features><Location x="0.0" y="0.0"/><Polyline><PolyBegin x="1.650" y="0.387"/><PolyStepSegment x="1.650" y="0.475"/><LineDescRef id="ROUND_8"/></Polyline></Features></Set>
          <Set net="ZEROCROSS" testPoint="false" plate="TRUE" padUsage="VIA" geometry="VIA"><Pad padstackDefRef="VIA"><Location x="1.650" y="0.475"/><StandardPrimitiveRef id="CIRCLE_1"/></Pad></Set>
          <Set net="ZEROCROSS" padUsage="TERMINATION" componentRef="U13"><Pad padstackDefRef="SMD"><Xform rotation="90"/><Location x="1.0" y="1.0"/><StandardPrimitiveRef id="RECTCENTER_2"/><PinRef pin="13" componentRef="U13"/></Pad></Set>
          <Set net="GND" polarity="NEGATIVE"><Features><Xform rotation="90.000"/><Location x="3.0" y="1.0"/><UserPrimitiveRef id="FIGURE_OBLONG"/></Features></Set>
          <Set><Features><Xform rotation="90" mirror="true"/><Location x="1" y="0"/><Line startX="0" startY="0" endX="0.1" endY="0"><LineDescRef id="ROUND_8"/></Line></Features></Set>
        </LayerFeature>
        <LayerFeature layerRef="DRILL_1-6">
          <Set net="ZEROCROSS" geometry="VIA"><ColorRef id="COLOR_DRILL_1-6"/><Hole name="H1" diameter="0.024" platingStatus="VIA" plusTol="0.0" minusTol="0.0" x="1.650" y="0.475"/></Set>
          <Set><SlotCavity name="S860" platingStatus="PLATED" plusTol="0.003" minusTol="0.003"><Outline><Polygon><PolyBegin x="3.35" y="1.12"/><PolyStepSegment x="3.31" y="1.12"/></Polygon><LineDesc lineEnd="ROUND" lineWidth="0"/></Outline></SlotCavity></Set>
        </LayerFeature>
      </Step>
    </CadData>
  </Ecad>
</IPC-2581>"#;
