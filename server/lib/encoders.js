import { FFMPEG_PATH, run } from '../ffmpeg.js';

const hardwareEncoders = [
  { codec: 'h264_nvenc', label: 'NVIDIA NVENC', format: 'yuv420p',
    options: (quality) => ['-preset', 'p4', '-rc', 'vbr', '-cq', quality, '-b:v', '0'] },
  { codec: 'h264_qsv', label: 'Intel Quick Sync', format: 'nv12',
    options: (quality) => ['-global_quality', quality] },
  { codec: 'h264_amf', label: 'AMD AMF', format: 'nv12',
    options: (quality) => ['-rc', 'cqp', '-qp_i', quality, '-qp_p', quality] },
];

const probes = new Map();

export function encoderArgs(encoder, draft) {
  const quality = draft ? '28' : '20';
  return [
    '-c:v', encoder.codec, ...encoder.options(quality), '-pix_fmt', encoder.format,
  ];
}

async function probeHardware({ width, height, fps }, draft) {
  for (const encoder of hardwareEncoders) {
    // Listing the codec only confirms that FFmpeg was built with its wrapper.
    // Encode actual frames to verify the driver and the chosen output size.
    const result = await run(FFMPEG_PATH, [
      '-hide_banner', '-nostdin', '-loglevel', 'error',
      '-f', 'lavfi', '-i', `color=size=${width}x${height}:rate=${fps}`,
      '-frames:v', '8', ...encoderArgs(encoder, draft), '-f', 'null', '-',
    ], { timeout: 5000 });
    if (!result.failed) return encoder;
  }
  return null;
}

export function availableHardware(plan, draft) {
  const key = `${plan.width}x${plan.height}@${plan.fps}:${draft}`;
  if (!probes.has(key)) probes.set(key, probeHardware(plan, draft));
  return probes.get(key);
}
