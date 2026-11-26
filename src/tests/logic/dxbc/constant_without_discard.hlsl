static const uint4 data[3] = {
    uint4(13, 27, 68, 183), uint4(14, 72, 45, 184), uint4(73, 12, 55, 86)
};
float4 main(float4 p:SV_POSITION) : SV_Target {
    return (float4)data[((uint)p.x) % 3u] / 255.0;
}