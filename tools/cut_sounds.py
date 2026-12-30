"""Cut short clicks out of Kenney's CC0 recordings into WAV files. Usage: cut_sounds.py SOURCES_DIR OUT_DIR"""
import subprocess,sys,base64,io,wave,numpy as np
S=sys.argv[1]; I='kenney_impact-sounds/x/Audio/impact'; R='kenney_rpg-audio/x/Audio/'
SR=44100
# name: (file, length ms, high-pass Hz)
C={}
for i in range(5): C[f'wood{i}']=(f'{I}Wood_light_00{i}',42,160)
for i in range(4): C[f'plank{i}']=(f'{I}Plank_medium_00{i}',55,200)
for i in range(4): C[f'plate{i}']=(f'{I}Plate_light_00{i}',26,900)
for i in range(3): C[f'heavy{i}']=(f'{I}Wood_heavy_00{i}',70,70)
for i in range(3): C[f'tin{i}']=(f'{I}Tin_medium_00{i}',40,300)
for i in range(3): C[f'soft{i}']=(f'{I}Soft_medium_00{i}',45,90)
C['latch']=(R+'metalLatch',45,500); C['click']=(R+'metalClick',70,700)
C['ting']=(I+'Metal_light_003',190,900); C['book']=(R+'bookClose',60,150); C['page']=(R+'bookFlip3',180,500)
import os; O=sys.argv[2]
for n,(f,ms,hp) in C.items():
    a=np.frombuffer(subprocess.run(['ffmpeg','-v','error','-i',f'{S}/{f}.ogg','-af',f'highpass=f={hp}','-ac','1','-ar',str(SR),'-f','f32le','-'],capture_output=True,check=True).stdout,'f4').copy()
    on=max(0,int(np.argmax(np.abs(a)>.12*np.abs(a).max()))-30); a=a[on:on+int(SR*ms/1000)]
    k=len(a)//2; a[-k:]*=np.cos(np.linspace(0,np.pi/2,k))**2; a[:20]*=np.linspace(0,1,20)
    a*=.9/np.abs(a).max(); w=wave.open(f'{O}/{n}.wav','wb'); w.setparams((1,2,SR,0,'NONE','')); w.writeframes((a*32767).astype('<i2').tobytes()); w.close()
