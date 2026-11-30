static const uint4 data[3] = {
  uint4(0x7f000004, 27, 68, 183), uint4(14, 72, 45, 184), uint4(73, 12, 55, 86)
};
float4 main(float4 p:SV_POSITION) : SV_Target {
  uint4 v=data[((uint)p.x)%3u];
  clip((float)v.y - p.y);
  return (float4)v / 255.0;
}