import { useEffect, useState } from 'react';
import { Camera } from 'lucide-react';
import { avatarColorFor } from '../types';

interface AvatarProps {
  blobHash?: string | null;
  mediaBaseUrl: string;
  seed: string;
  name: string;
  size?: number;
  dotColor?: string;
  dotBorderColor?: string;
  editable?: boolean;
  onClick?: (e: React.MouseEvent) => void;
  title?: string;
}

export function Avatar({
  blobHash,
  mediaBaseUrl,
  seed,
  name,
  size = 38,
  dotColor,
  dotBorderColor = 'var(--v-sidebar)',
  editable = false,
  onClick,
  title,
}: AvatarProps) {
  const [imgErr, setImgErr] = useState(false);

  // Reset image error state whenever blobHash or mediaBaseUrl changes
  useEffect(() => {
    setImgErr(false);
  }, [blobHash, mediaBaseUrl]);

  const initial = (name || 'V').slice(0, 1);
  const showImg = Boolean(blobHash && mediaBaseUrl && !imgErr);
  const fontSize = Math.max(10, Math.round(size * 0.36));
  const dotSize = Math.max(9, Math.round(size * 0.28));

  return (
    <div
      onClick={onClick}
      title={title}
      className={`group relative shrink-0 ${onClick ? 'cursor-pointer' : ''}`}
      style={{ width: size, height: size }}
    >
      <div
        className="w-full h-full rounded-full overflow-hidden flex items-center justify-center font-semibold text-white shadow-xs relative"
        style={{
          background: showImg ? 'var(--v-input-bg)' : avatarColorFor(seed),
          fontSize,
        }}
      >
        {showImg ? (
          <img
            src={`${mediaBaseUrl}/media/${blobHash}`}
            alt={name}
            onError={() => setImgErr(true)}
            className="w-full h-full object-cover object-center block"
            draggable={false}
          />
        ) : (
          initial
        )}

        {editable && (
          <div className="absolute inset-0 bg-black/45 opacity-0 group-hover:opacity-100 transition flex items-center justify-center text-white">
            <Camera size={Math.max(14, Math.round(size * 0.34))} />
          </div>
        )}
      </div>
      {dotColor && (
        <span
          className="absolute rounded-full"
          style={{
            width: dotSize,
            height: dotSize,
            right: -1,
            bottom: -1,
            background: dotColor,
            border: `2px solid ${dotBorderColor}`,
          }}
        />
      )}
    </div>
  );
}
