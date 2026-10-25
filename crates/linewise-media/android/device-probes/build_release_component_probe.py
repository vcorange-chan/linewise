"""Standalone test APK only; never invokes Gradle/Rust or modifies main APK."""
import argparse,hashlib,json,os,subprocess,zipfile
from pathlib import Path
p=argparse.ArgumentParser()
p.add_argument('--output',type=Path,required=True)
p.add_argument('--sdk',type=Path,default=Path('D:/Android/sdk'))
p.add_argument('--java-home',type=Path,default=Path('D:/Android/AndroidStudio/jbr'))
p.add_argument('--keystore',type=Path,default=Path.home()/'.android/debug.keystore')
a=p.parse_args();a.output.mkdir(parents=True,exist_ok=False)
base=Path(__file__).resolve().parent;tools=a.sdk/'build-tools/36.0.0';android=a.sdk/'platforms/android-35/android.jar'
env=os.environ.copy();env['JAVA_HOME']=str(a.java_home);env['JAVA_TOOL_OPTIONS']='-XX:ActiveProcessorCount=1';env['PATH']=str(a.java_home/'bin')+os.pathsep+env['PATH']
commands=[]
def run(args,name):
 commands.append([str(v) for v in args]);r=subprocess.run(commands[-1],env=env,capture_output=True)
 (a.output/(name+'.log')).write_bytes(r.stdout+r.stderr)
 if r.returncode: raise SystemExit(f'{name} failed {r.returncode}; see isolated log')
classes=a.output/'classes';classes.mkdir();dex=a.output/'dex';dex.mkdir()
run([a.java_home/'bin/javac.exe','-encoding','UTF-8','-source','8','-target','8','-Xlint:-options','-classpath',android,'-d',classes,base/'CompleteWordsReleaseProbe.java'],'javac')
run([tools/'d8.bat','--lib',android,'--min-api','26','--output',dex,*classes.rglob('*.class')],'d8')
unsigned=a.output/'unsigned.apk'
run([tools/'aapt2.exe','link','-I',android,'--manifest',base/'AndroidManifest.xml','-o',unsigned],'aapt2')
with zipfile.ZipFile(unsigned,'a',zipfile.ZIP_DEFLATED) as z:
 for d in dex.glob('*.dex'):z.write(d,d.name)
aligned=a.output/'aligned.apk';apk=a.output/'ctc-release-component.apk'
run([tools/'zipalign.exe','-f','4',unsigned,aligned],'zipalign')
run([tools/'apksigner.bat','sign','--ks',a.keystore,'--ks-key-alias','androiddebugkey','--ks-pass','pass:android','--key-pass','pass:android','--out',apk,aligned],'sign')
run([tools/'apksigner.bat','verify','--verbose','--print-certs',apk],'verify')
verify=(a.output/'verify.log').read_text(errors='replace')
cert='90672631504565476d74bae8f51b0a2d791a8aedefa7b71c80c8e0653dfe212c'
if cert not in verify:raise SystemExit('Signing certificate differs from fixed main release')
result={'scope':'standalone Java test APK, no production app/Gradle/Rust build','apk':str(apk),'sha256':hashlib.sha256(apk.read_bytes()).hexdigest(),'certificate_sha256':cert,'commands':commands,'models_or_api_run':False,'gradle_or_rust_invoked':False,'sources':{f.name:hashlib.sha256(f.read_bytes()).hexdigest() for f in [base/'CompleteWordsReleaseProbe.java',base/'AndroidManifest.xml']}}
(a.output/'build-receipt.json').write_text(json.dumps(result,indent=2),encoding='utf-8');print(json.dumps(result))
