export const videoExtensions = [
  '.mp4', '.mov', '.m4v', '.webm', '.mkv', '.avi',
  '.mts', '.m2ts', '.m2t', '.ts', '.mpg', '.mpeg', '.m2v',
  '.wmv', '.asf', '.flv', '.3gp', '.3g2', '.ogv', '.vob', '.mxf',
];

export function supportsVideoFilename(name) {
  const dot = name.lastIndexOf('.');
  return dot >= 0 && videoExtensions.includes(name.slice(dot).toLowerCase());
}
