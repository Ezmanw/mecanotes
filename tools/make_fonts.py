"""Make the small static fonts in assets/fonts and ui/icons.slint. Usage: make_fonts.py GoogleSansFlex.ttf MaterialSymbolsRounded.ttf"""
import sys
from fontTools.ttLib import TTFont
from fontTools.varLib.instancer import instantiateVariableFont as inst
from fontTools import subset
ICONS="""search close add edit mic checklist sticky_note_2 group check delete palette push_pin arrow_back content_copy ios_share expand_more chevron_right animation volume_up touch_app lock bolt save flag play_arrow pause backspace restore_from_trash person_add tune undo pause_circle""".split()
def name(f,fam,w):
    n=f['name']
    for i,v in((1,fam),(2,'Regular'),(3,f'{fam} {w}'),(4,f'{fam} {w}'),(6,f'{fam}-{w}'.replace(' ',''))): n.setName(v,i,3,1,0x409)
    for i in(16,17,21,22,25): n.removeNames(nameID=i)
    f['OS/2'].usWeightClass=w; f['OS/2'].fsSelection=0x40; f['head'].macStyle=0
    if 'STAT' in f: del f['STAT']
def sub(f,**k):
    o=subset.Options(); o.layout_features=['kern','liga','mark','mkmk','ccmp','locl','tnum'] if 'unicodes' in k and len(k['unicodes'])>100 else []; o.name_IDs=['*']; o.notdef_outline=True; o.glyph_names=False
    s=subset.Subsetter(o); s.populate(**k); s.subset(f)
U=[*range(0x20,0x250),*range(0x2b0,0x370),*range(0x370,0x530),*range(0x1e00,0x1f00),*range(0x2000,0x2070),*range(0x20a0,0x20c0),*range(0x2100,0x2200),*range(0x2200,0x2270)]
for w in(500,700,850):
    f=TTFont(sys.argv[1]); ax={a.axisTag:a.defaultValue for a in f['fvar'].axes}; ax.update(wght=w); ax['ROND']=100
    f=inst(f,ax); name(f,'Mecano Sans',w if w<850 else 900); sub(f,unicodes=U); f.save(f'assets/fonts/MecanoSans-{w}.ttf')
cps=None
for fill in(0,1):
    f=TTFont(sys.argv[2]); ax={a.axisTag:a.defaultValue for a in f['fvar'].axes}; ax.update(FILL=fill,wght=500,opsz=24)
    f=inst(f,ax); rev={g:c for c,g in f.getBestCmap().items()}
    if cps is None: cps={i:rev[i] for i in ICONS if i in rev}; print('missing',set(ICONS)-set(cps))
    if 'GSUB' in f: del f['GSUB']
    name(f,'Mecano Icons'+(' Fill' if fill else ''),500); sub(f,unicodes=list(cps.values())); f.save(f'assets/fonts/MecanoIcons{"Fill" if fill else ""}.ttf')
open('ui/icons.slint','w').write('// Made by tools/make_fonts.py\nexport global Icons {\n'+''.join(f'    out property <string> {i.replace("_","-")}: "\\u{{{c:x}}}";\n' for i,c in cps.items())+'}\n')
